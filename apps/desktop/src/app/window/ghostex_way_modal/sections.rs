//! One task from start to finish with a coordinator, then what else a coordinator can do.
//!
//! CDXC:Onboarding 2026-12-27 DECISION:
//! User: "focus on 1 flow, coordinator -> ask for live page -> get page in inbox -> answer it -> get live page to review. can ask coordintoat for man things and it can use multiple subs and spawn wrokers on many machines and with many subs". Then, on a heading that said "One task, start to finish": "coordinator isn't about 1 task it's about doing 10 tasks at the same time with the same agent thread as opposed to each task or piece of work needing a thread". So the comparison comes first, and every step speaks of many tasks. Supersedes the 2026-12-12 guide's "Your first chat, step by step" and its six unrelated examples.
use super::super::native_modal_kit::{css_mix, hsla, modal_icon, words::tr_text};
use super::hero::margin;
use super::window::GpuiGhostexWayModalWindow;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, img, px,
};

const MORE: [(&str, &str, &str); 3] = [
    (
        "titlebar/git-branch.svg",
        "With any agent",
        "Claude can lead and hand work to Codex, or the other way around.",
    ),
    (
        "titlebar/browser.svg",
        "On all your computers",
        "It can start agents on your other computers and on cloud machines.",
    ),
    (
        "titlebar/chart-bar.svg",
        "With all your subscriptions",
        "It can use several Claude and Codex accounts, so one limit doesn’t stop the work.",
    ),
];

#[derive(Clone, Copy)]
enum Picture {
    Threads,
    Ask,
    Inbox,
    Designs,
    Review,
}

struct Lesson {
    title: &'static str,
    /// What the user types or picks; the Inbox step has nothing to say.
    prompt: Option<&'static str>,
    explanation: &'static str,
    picture: Picture,
}

const GUIDE: [Lesson; 5] = [
    Lesson {
        title: "Tell it everything",
        prompt: Some(
            "Juniper 3.0 goes out Friday: shared budgets, bank sync, offline mode and a setup guide.",
        ),
        explanation: "Turn on Coordinator above the chat box and write down all of it. It starts an agent for each piece, and they work at the same time.",
        picture: Picture::Threads,
    },
    Lesson {
        title: "Keep adding work",
        prompt: Some("Also, how should linking a bank look? Show me options on a Live page."),
        explanation: "Don’t wait for the others to finish. A Live page shows you designs, plans or numbers to look at, right in the chat.",
        picture: Picture::Ask,
    },
    Lesson {
        title: "What needs you is in one place",
        prompt: None,
        explanation: "Questions and pages from all the tasks come to your Inbox. While one waits for you, the rest keep going.",
        picture: Picture::Inbox,
    },
    Lesson {
        title: "Answer on the page",
        prompt: Some("Search first, please."),
        explanation: "Pick one, add a note and send. Your answer goes straight to the agent that made the page.",
        picture: Picture::Designs,
    },
    Lesson {
        title: "Review what’s done",
        prompt: Some("Looks good, ship it."),
        explanation: "Finished work comes back as a page too. Say yes, or ask for changes, and go on with the next one.",
        picture: Picture::Review,
    },
];

/// The work in the comparison: what the coordinator in the pictures below was asked for.
const TASKS: [&str; 6] = [
    "Shared budgets",
    "Bank sync",
    "Offline mode",
    "Fix the CSV import",
    "Setup guide",
    "Release notes",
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
        let steps = MORE.iter().enumerate().map(|(i, &(icon, title, body))| {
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
                        .child(modal_icon(icon, 24., p.accent)),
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
            .child(self.heading(0, "With a coordinator", "One chat, ten tasks at once"))
            .child(self.comparison(available, narrow))
            .children(
                GUIDE
                    .iter()
                    .enumerate()
                    .map(|(i, lesson)| self.lesson(i, lesson, available, narrow)),
            )
            .child(div().mt(px(40.)).child(self.heading(
                1,
                "The same coordinator",
                "It uses everything you have",
            )))
            .child(
                div()
                    .flex()
                    .when(narrow, |row| row.flex_col())
                    .gap(px(24.))
                    .children(steps),
            )
    }

    /// A chat for every task beside one chat for all of them.
    fn comparison(&self, available: f32, narrow: bool) -> Div {
        let p = self.colors;
        let side = if narrow {
            available
        } else {
            (available - 24.) / 2.
        };
        let panel = |title: &'static str, about: &'static str| {
            div()
                .w(px(side))
                .flex_none()
                .flex()
                .flex_col()
                .rounded(px(14.))
                .border_1()
                .border_color(hsla(p.line))
                .p(px(20.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(18.))
                        .line_height(px(24.))
                        .child(tr_text(title)),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .mb(px(16.))
                        .text_size(px(14.))
                        .line_height(px(21.))
                        .text_color(hsla(p.muted))
                        .child(tr_text(about)),
                )
        };
        let chip = |task: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(9.))
                .bg(hsla(p.card))
                .px(px(12.))
                .h(px(36.))
                .text_size(px(13.))
                .child(modal_icon("titlebar/message-circle.svg", 15., p.muted))
                .child(tr_text(task))
        };
        let pairs = || {
            TASKS.chunks(2).map(|pair| {
                div()
                    .flex()
                    .gap(px(8.))
                    .children(pair.iter().map(|task| chip(task).flex_1().min_w_0()))
            })
        };
        let many = panel(
            "Without: a chat for every task",
            "You open each one, explain it, and go around checking them all.",
        )
        .child(div().flex().flex_col().gap(px(8.)).children(pairs()));
        let one = panel(
            "With: one chat for all of them",
            "You talk to the coordinator. It starts the agents and follows them.",
        )
        .border_color(hsla(p.accent))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(9.))
                .bg(hsla(p.accent))
                .text_color(hsla(p.ink))
                .font_weight(FontWeight::SEMIBOLD)
                .px(px(12.))
                .h(px(36.))
                .text_size(px(13.))
                .child(modal_icon("titlebar/crown-filled.svg", 16., p.ink))
                .child(tr_text("You and your coordinator")),
        )
        .child(
            div()
                .mt(px(8.))
                .ml(px(17.))
                .pl(px(15.))
                .border_l_1()
                .border_color(hsla(p.accent))
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(pairs()),
        );
        div()
            .flex()
            .when(narrow, |row| row.flex_col())
            .gap(px(24.))
            .pb(px(36.))
            .child(self.enter(("way-many", 0), 1, many))
            .child(self.enter(("way-one", 0), 2, one))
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
        let bubble = lesson.prompt.map(|prompt| {
            div().flex().justify_end().w_full().child(
                div()
                    .max_w_full()
                    .bg(hsla(p.card))
                    .rounded(px(17.))
                    .rounded_br(px(4.))
                    .px(px(16.))
                    .py(px(11.))
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .child(tr_text(prompt)),
            )
        });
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
            .children(
                bubble
                    .map(|bubble| self.enter(("way-bubble", i), 1, bubble.mt(px(18.)).mb(px(8.)))),
            )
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
            ));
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
        // The first three are gxserver's too, for the page it shows, so they come from there.
        let (picture, (w, h), (x, y, crop_w, crop_h)) = match picture {
            Picture::Threads => (Err("delegate"), desktop, (580., 185., 780., 375.)),
            Picture::Designs => (Err("page-bank"), desktop, (224., 164., 1152., 748.)),
            Picture::Inbox => (Err("inbox"), desktop, (580., 410., 780., 464.)),
            Picture::Ask => (
                Ok("onboarding/way-page-card.webp"),
                (1432., 492.),
                (0., 0., 1432., 492.),
            ),
            Picture::Review => (
                Ok("onboarding/way-page-review.webp"),
                (1560., 1320.),
                (0., 0., 1560., 1320.),
            ),
        };
        let scale = width / crop_w;
        let frame = frame.w(px(width)).h(px(crop_h * scale));
        let image = match picture {
            Ok(path) => Some(img(path)),
            Err(name) => self.pictures.get(name).cloned().map(img),
        };
        frame.children(image.map(|image| {
            image
                .absolute()
                .left(px(-x * scale))
                .top(px(-y * scale))
                .w(px(w * scale))
                .h(px(h * scale))
        }))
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
                "Open Ghostex AI in the sidebar. Ask how something works or have it change a setting for you.",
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
