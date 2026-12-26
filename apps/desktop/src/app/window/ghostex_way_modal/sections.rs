//! The first chat, then a walkthrough pairing each short request with its result.
use super::super::native_modal_kit::{css_mix, hsla, modal_icon, words::tr_text};
use super::hero::margin;
use super::window::GpuiGhostexWayModalWindow;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, ObjectFit, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px,
};

const START: [(&str, &str, &str); 3] = [
    (
        "titlebar/message-plus.svg",
        "Open a chat",
        "Click New session in the sidebar. Pick a project and an agent, like Claude Code or Codex.",
    ),
    (
        "titlebar/git-branch.svg",
        "Choose how to work",
        "For a single task, just type in a regular thread. For ongoing work, we recommend one coordinator per project.",
    ),
    (
        "titlebar/send.svg",
        "Start a coordinator",
        "Turn on Coordinator above the chat box. Tell it your goal. Keep coming back to this chat for new tasks and follow-ups.",
    ),
];

#[derive(Clone, Copy)]
enum Picture {
    Threads,
    Designs,
    Inbox,
    Report,
    Phones,
}

struct Lesson {
    title: &'static str,
    prompt: &'static str,
    explanation: &'static str,
    picture: Picture,
    caption: &'static str,
}

const GUIDE: [Lesson; 5] = [
    Lesson {
        title: "Start with the goal",
        prompt: "Get Juniper 3.0 ready for Friday.",
        explanation: "Your coordinator briefs a thread for each task. Separate tasks can run at the same time. If two need to change the same code, it can have one wait for the other.",
        picture: Picture::Threads,
        caption: "The threads report back to one chat. You can keep talking there as they work.",
    },
    Lesson {
        title: "Follow up in the same chat",
        prompt: "Show me ways to link a bank.",
        explanation: "Ask for options right here. Your coordinator can send the request back to the bank sync thread, so you don’t have to find it or explain the feature again.",
        picture: Picture::Designs,
        caption: "On the Live page, compare the designs, pick one and send your choice.",
    },
    Lesson {
        title: "Say when to ask you",
        prompt: "Always ask before posting release notes.",
        explanation: "Confirm the preference to save it for future tasks. When it’s time to publish, answer Yes or No in the Inbox above the chat box. Other threads can keep going while you decide.",
        picture: Picture::Inbox,
        caption: "The Inbox also holds design choices, questions and to-dos.",
    },
    Lesson {
        title: "Get a report you can scan",
        prompt: "Show unstarted issues on a Live page.",
        explanation: "Ask for a Live page to see what’s left. Click Open to read the report, then tell your coordinator which issue to tackle next.",
        picture: Picture::Report,
        caption: "This report found 12 open GitHub issues nobody had started.",
    },
    Lesson {
        title: "Pick up from your phone",
        prompt: "Tell me when the bank tests finish.",
        explanation: "Choose Connect a Phone in the sidebar menu and scan the code. Open the same chat on your phone to answer questions and review Live pages while your computer works.",
        picture: Picture::Phones,
        caption: "Choose which banks to ship from your iPhone or Android phone.",
    },
];

impl GpuiGhostexWayModalWindow {
    fn heading(&self, index: usize, label: &'static str, title: &'static str) -> Div {
        div()
            .w_full()
            .mb(px(21.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                self.enter(
                    ("way-kicker", index),
                    0,
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(self.colors.accent))
                        .child(tr_text(label)),
                ),
            )
            .child(
                self.enter(
                    ("way-heading", index),
                    1,
                    div()
                        .text_size(px(32.))
                        .line_height(px(39.))
                        .font_weight(FontWeight::BOLD)
                        .child(tr_text(title)),
                ),
            )
    }

    pub(super) fn render_walkthrough(&self, width: f32) -> Div {
        let p = self.colors;
        let available = width - margin(width) * 2.;
        let narrow = available < 700.;
        let step_width = if narrow {
            available
        } else {
            (available - 48.) / 3.
        };
        let steps = START.iter().enumerate().map(|(i, &(icon, title, body))| {
            let step = div()
                .w(px(step_width))
                .flex_none()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(hsla(p.line))
                .pt(px(17.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .text_color(hsla(p.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(modal_icon(icon, 24., p.accent))
                        .child(format!("{:02}", i + 1)),
                )
                .child(
                    div()
                        .mt(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(20.))
                        .line_height(px(25.))
                        .child(tr_text(title)),
                )
                .child(self.explanation(body));
            self.enter(("way-step", i), 2 + i as u32, step)
        });
        div()
            .w(px(available))
            .flex_none()
            .pt(px(30.))
            .flex()
            .flex_col()
            .child(self.heading(0, "Start here", "Your first chat, step by step"))
            .child(
                div()
                    .flex()
                    .when(narrow, |row| row.flex_col())
                    .gap(px(24.))
                    .children(steps),
            )
            .child(div().mt(px(66.)).child(self.heading(
                1,
                "Try it with a coordinator",
                "Get an app ready for launch",
            )))
            .children(
                GUIDE
                    .iter()
                    .enumerate()
                    .map(|(i, lesson)| self.lesson(i, lesson, available, narrow)),
            )
    }

    fn explanation(&self, text: &'static str) -> Div {
        div()
            .mt(px(9.))
            .text_size(px(15.))
            .line_height(px(23.))
            .text_color(hsla(self.colors.muted))
            .child(tr_text(text))
    }

    fn lesson(&self, i: usize, lesson: &Lesson, available: f32, narrow: bool) -> Div {
        let p = self.colors;
        let gap = if narrow { 20. } else { 36. };
        let text_width = if narrow { available } else { available * 0.35 };
        let image_width = if narrow {
            available
        } else {
            available - gap - text_width
        };
        let bubble = div().flex().justify_end().w_full().child(
            div()
                .max_w_full()
                .bg(hsla(p.card))
                .rounded(px(17.))
                .rounded_br(px(4.))
                .px(px(16.))
                .py(px(11.))
                .text_size(px(15.))
                .line_height(px(22.))
                .child(tr_text(lesson.prompt)),
        );
        let title = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(hsla(p.accent))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{:02}", i + 1)),
            )
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(26.))
                    .line_height(px(31.))
                    .child(tr_text(lesson.title)),
            );
        let text = div()
            .w(px(text_width))
            .flex_none()
            .flex()
            .flex_col()
            .child(self.enter(("way-title", i), 0, title))
            .child(self.enter(("way-bubble", i), 1, bubble.mt(px(18.)).mb(px(8.))))
            .child(self.enter(("way-detail", i), 2, self.explanation(lesson.explanation)));
        let picture = div()
            .w(px(image_width))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(self.enter(
                ("way-picture", i),
                2,
                self.picture(lesson.picture, image_width),
            ))
            .child(
                self.enter(
                    ("way-caption", i),
                    1,
                    div()
                        .w_full()
                        .text_center()
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .text_color(hsla(p.muted))
                        .child(tr_text(lesson.caption)),
                ),
            );
        let row = div()
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(gap))
            .when(narrow, |row| row.flex_col())
            .border_t_1()
            .border_color(hsla(p.line))
            .py(px(36.));
        if !narrow && i % 2 == 1 {
            row.child(picture).child(text)
        } else {
            row.child(text).child(picture)
        }
    }

    fn picture(&self, picture: Picture, width: f32) -> Div {
        let frame = div()
            .relative()
            .rounded(px(12.))
            .overflow_hidden()
            .shadow_lg()
            .bg(hsla(self.colors.card));
        // Frame the answer and its controls at a readable scale. Coordinates are in the
        // original README screenshots, including the single report in gx-hero-9.webp.
        let desktop = (1600., 1047.);
        if matches!(picture, Picture::Phones) {
            let width = width.min(390.);
            let frame = frame.w(px(width)).h(px(width * 1.037));
            return match self.pictures.get("phones").cloned() {
                Some(image) => frame.child(img(image).size_full().object_fit(ObjectFit::Contain)),
                None => frame,
            };
        }
        let (server_key, embedded_path, (w, h), (x, y, crop_w, crop_h)) = match picture {
            Picture::Threads => (Some("delegate"), None, desktop, (580., 185., 780., 375.)),
            Picture::Designs => (Some("page-bank"), None, desktop, (224., 164., 1152., 748.)),
            Picture::Inbox => (Some("inbox"), None, desktop, (580., 410., 780., 464.)),
            Picture::Report => (
                None,
                Some("onboarding/way-coordinator.webp"),
                (1920., 1199.),
                (682., 372., 900., 337.),
            ),
            Picture::Phones => unreachable!(),
        };
        let scale = width / crop_w;
        let frame = frame.w(px(width)).h(px(crop_h * scale));
        if let Some(path) = embedded_path {
            frame.child(
                img(path)
                    .absolute()
                    .left(px(-x * scale))
                    .top(px(-y * scale))
                    .w(px(w * scale))
                    .h(px(h * scale)),
            )
        } else if let Some(image) = server_key.and_then(|key| self.pictures.get(key).cloned()) {
            frame.child(
                img(image)
                    .absolute()
                    .left(px(-x * scale))
                    .top(px(-y * scale))
                    .w(px(w * scale))
                    .h(px(h * scale)),
            )
        } else {
            frame
        }
    }

    pub(super) fn render_finish(&self, cx: &mut Context<Self>) -> Div {
        let p = self.colors;
        let start = div()
            .id("ghostex-way-start")
            .role(gpui::Role::Button)
            .aria_label("Start using Ghostex")
            .h(px(50.))
            .px(px(26.))
            .mt(px(24.))
            .rounded(px(12.))
            .flex()
            .gap(px(10.))
            .items_center()
            .justify_center()
            .bg(hsla(p.accent))
            .text_color(hsla(p.ink))
            .text_size(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(move |s| s.bg(hsla(css_mix(p.text, 0.18, p.accent))).shadow_md())
            .active(move |s| s.bg(hsla(css_mix(p.ink, 0.12, p.accent))))
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .child(tr_text("Start using Ghostex"))
            .child(modal_icon("titlebar/arrow-right.svg", 20., p.ink));
        let title = div()
            .mt(px(16.))
            .text_center()
            .text_size(px(42.))
            .line_height(px(50.))
            .font_weight(FontWeight::BOLD)
            .child(tr_text("Stuck? Just ask."));
        let help = div()
            .mt(px(12.))
            .max_w(px(430.))
            .text_center()
            .text_size(px(16.))
            .line_height(px(24.))
            .child(tr_text(
                "Open Ask Ghostex AI in the sidebar. Ask how something works or have it change a setting for you.",
            ));
        div()
            .w_full()
            .relative()
            .flex_none()
            .px(px(24.))
            .py(px(78.))
            .flex()
            .flex_col()
            .items_center()
            .child(self.landscape(true))
            .child(self.enter(
                ("way-flower", 0),
                0,
                div().child(modal_icon("titlebar/ghostex.svg", 48., p.accent)),
            ))
            .child(self.enter(("way-help", 0), 1, title))
            .child(self.enter(("way-help-copy", 0), 2, help))
            .child(self.enter(("way-start-in", 0), 3, start))
    }
}
