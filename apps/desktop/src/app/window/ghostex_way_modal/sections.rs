//! What "How Ghostex works" says and shows: the hero, the first chat step by step, five ways people
//! use Ghostex with the README's pictures (assets/onboarding/way-*.webp), and the button to start.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::*;
use super::window::GpuiGhostexWayModalWindow;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img,
    px,
};

/// The width every section lines up to.
const COLUMN_WIDTH: f32 = 880.0;
const PICTURE_WIDTH: f32 = 500.0;
/// The README pictures are 1600x1047.
const PICTURE_HEIGHT: f32 = 327.0;
const ROW_GAP: f32 = 44.0;
const CARD_GAP: f32 = 14.0;
const CARD_WIDTH: f32 = (COLUMN_WIDTH - 2.0 * CARD_GAP) / 3.0;

/// The hero chat box's suggestions.
const TRY_SAYING: [&str; 5] = [
    "live page",
    "show me options",
    "make a plan",
    "chart it",
    "tell me when it's done",
];

/// The first chat, step by step: icon, title, what to do, and the line to type (step two).
const FIRST_CHAT: [(&str, &str, &str, Option<&str>); 3] = [
    (
        "titlebar/message-plus.svg",
        "Open a chat",
        "Press New session at the top of the sidebar, then pick a project and an agent, like Claude Code or Codex.",
        None,
    ),
    (
        "titlebar/send.svg",
        "Say what you want",
        "Plain words, the way you'd ask a teammate. Add how you want the answer.",
        Some("Add a dark mode switch to Settings. Live page when you're done."),
    ),
    (
        "titlebar/inbox.svg",
        "Answer when it asks",
        "Questions, finished pages and to-dos wait in the Inbox above the chat box. Most take one click.",
        None,
    ),
];

struct Way {
    picture: &'static str,
    /// The phones picture is taller than wide: it sits on a backdrop instead of filling the frame.
    contain: bool,
    title: &'static str,
    body: &'static str,
    you_say: &'static str,
    caption: &'static str,
}

const WAYS: [Way; 5] = [
    Way {
        picture: "onboarding/way-delegate.webp",
        contain: false,
        title: "Hand off a whole project",
        body: "Turn on Coordinator when you start a chat. It splits the work into threads, each in its own worktree and on any agent, and their reports come back to this one chat.",
        you_say: "Juniper 3.0 goes out Friday. A thread per piece, and show me choices as Live pages.",
        caption: "The coordinator starts a thread for each piece and says what's done.",
    },
    Way {
        picture: "onboarding/way-coordinator.webp",
        contain: false,
        title: "Get a report about everything",
        body: "Say \"live page\" and the agent answers with a page you can read in a minute: what's done, what's moving and what's blocked. The Work panel beside it is sorted by what needs you.",
        you_say: "live page: where is everything?",
        caption: "A report with its Live pages, and the Work panel on the right.",
    },
    Way {
        picture: "onboarding/way-page-bank.webp",
        contain: false,
        title: "Ask for options, get real screens",
        body: "Designs come back drawn as the real screen, the recommended one marked, with what each costs. Pick one and the agent gets your answer.",
        you_say: "How should linking a bank look for a new household? Show me options.",
        caption: "Three ways to link a bank, each drawn as the real screen.",
    },
    Way {
        picture: "onboarding/way-inbox.webp",
        contain: false,
        title: "Everything that needs you, in one Inbox",
        body: "Questions, pages to answer and to-dos wait above the chat box. Answer right from the list: Yes, No, Done or a pick.",
        you_say: "Ask me before anything goes public.",
        caption: "Pages, questions and to-dos, answered from the list.",
    },
    Way {
        picture: "onboarding/way-phones.webp",
        contain: true,
        title: "Keep going from your phone",
        body: "Pair your phone with Connect a Phone in the sidebar's menu. The same chats, Inbox and Live pages go with you, so you can answer from anywhere while your computer does the work.",
        you_say: "Tell me when it's done.",
        caption: "The same chat and Work panel on iPhone and Android.",
    },
];

impl GpuiGhostexWayModalWindow {
    pub(super) fn render_hero(&self) -> AnyElement {
        let p = self.palette;
        let eyebrow = div()
            .px(px(12.0))
            .py(px(4.0))
            .rounded_full()
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(p.muted))
            .child(tr_text("How Ghostex works"));
        let composer = div()
            .mt(px(30.0))
            .w(px(560.0))
            .h(px(56.0))
            .pl(px(20.0))
            .pr(px(10.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(16.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .shadow_lg()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .text_size(px(16.0))
                    .line_height(px(22.0))
                    .whitespace_nowrap()
                    .child(self.typed_text())
                    .child(
                        div()
                            .ml(px(1.0))
                            .w(px(2.0))
                            .h(px(20.0))
                            .rounded(px(1.0))
                            .bg(hsla(p.foreground)),
                    ),
            )
            .child(
                div()
                    .size(px(36.0))
                    .flex_none()
                    .rounded(px(11.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(p.foreground))
                    .child(modal_icon("titlebar/arrow-up.svg", 18.0, p.surface)),
            );
        let chips = div()
            .mt(px(16.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(
                div()
                    .mr(px(2.0))
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text("Try saying")),
            )
            .children(TRY_SAYING.iter().map(|phrase| {
                div()
                    .px(px(12.0))
                    .py(px(5.0))
                    .rounded_full()
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.panel))
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .child(*phrase)
            }));
        div()
            .w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
            .items_center()
            .child(self.enter("ghostex-way-enter-eyebrow", 0, eyebrow))
            .child(
                self.enter(
                    "ghostex-way-enter-title",
                    1,
                    div()
                        .mt(px(20.0))
                        .text_size(px(44.0))
                        .line_height(px(50.0))
                        .font_weight(FontWeight::BOLD)
                        .child(tr_text("Just say what you want.")),
                ),
            )
            .child(
                self.enter(
                    "ghostex-way-enter-subtitle",
                    2,
                    div()
                        .mt(px(14.0))
                        .max_w(px(640.0))
                        .text_center()
                        .text_size(px(17.0))
                        .line_height(px(26.0))
                        .text_color(hsla(p.muted))
                        .child(tr_text(
                            "Every chat is an agent working in one of your projects. Ask in plain words, and Ghostex keeps the work, the questions and the results in one place.",
                        )),
                ),
            )
            .child(self.enter("ghostex-way-enter-composer", 3, composer))
            .child(self.enter("ghostex-way-enter-chips", 4, chips))
            .into_any_element()
    }

    pub(super) fn render_first_chat(&self) -> AnyElement {
        let p = self.palette;
        let cards = FIRST_CHAT
            .iter()
            .enumerate()
            .map(|(index, &(icon, title, body, example))| {
                div()
                    .w(px(CARD_WIDTH))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .p(px(20.0))
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.panel))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(34.0))
                                    .rounded(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_1()
                                    .border_color(hsla(p.hairline))
                                    .bg(hsla(p.raised))
                                    .child(modal_icon(icon, 17.0, p.foreground)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(p.muted))
                                    .child(format!("{}", index + 1)),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(14.0))
                            .text_size(px(17.0))
                            .line_height(px(23.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr_text(title)),
                    )
                    .child(
                        div()
                            .mt(px(6.0))
                            .text_size(px(14.0))
                            .line_height(px(21.0))
                            .text_color(hsla(p.muted))
                            .child(tr_text(body)),
                    )
                    .children(example.map(|line| self.you_say_bubble(line, 13.5).mt(px(12.0))))
            });
        div()
            .mt(px(80.0))
            .w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
            .child(self.section_heading("Start here", "Your first chat, step by step"))
            .child(div().mt(px(20.0)).flex().gap(px(CARD_GAP)).children(cards))
            .into_any_element()
    }

    pub(super) fn render_ways(&self) -> AnyElement {
        let rows = WAYS
            .iter()
            .enumerate()
            .map(|(index, way)| self.way_row(index, way));
        div()
            .mt(px(80.0))
            .w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
            .child(self.section_heading("Every day", "Five ways people use Ghostex"))
            .children(rows)
            .into_any_element()
    }

    pub(super) fn render_finish(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let fills = p.primary_button_fills();
        let start = div()
            .id("ghostex-way-start")
            .role(gpui::Role::Button)
            .aria_label("Start using Ghostex")
            .h(px(44.0))
            .px(px(28.0))
            .rounded(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(fills.rest))
            .text_color(hsla(p.primary_button_text()))
            .text_size(px(15.0))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(move |style| style.bg(hsla(fills.hover)))
            .active(move |style| style.bg(hsla(fills.pressed)))
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .child(tr_text("Start using Ghostex"));
        div()
            .mt(px(72.0))
            .w(px(COLUMN_WIDTH))
            .py(px(36.0))
            .px(px(32.0))
            .flex()
            .flex_col()
            .items_center()
            .rounded(px(20.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(px(30.0))
                    .font_weight(FontWeight::BOLD)
                    .child(tr_text("Stuck? Just ask.")),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .max_w(px(560.0))
                    .text_center()
                    .text_size(px(15.0))
                    .line_height(px(23.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text(
                        "Ask Ghostex AI, pinned in the sidebar. It knows every setting and can change one for you.",
                    )),
            )
            .child(div().mt(px(22.0)).child(start))
            .into_any_element()
    }

    fn section_heading(&self, kicker: &'static str, title: &'static str) -> AnyElement {
        let p = self.palette;
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.muted))
                    .child(tr_text(kicker)),
            )
            .child(
                div()
                    .text_size(px(28.0))
                    .line_height(px(34.0))
                    .font_weight(FontWeight::BOLD)
                    .child(tr_text(title)),
            )
            .into_any_element()
    }

    /// One way to use Ghostex: the words and what you'd type on one side, its picture on the other,
    /// the sides swapping from row to row.
    fn way_row(&self, index: usize, way: &Way) -> AnyElement {
        let p = self.palette;
        let text = div()
            .w(px(COLUMN_WIDTH - PICTURE_WIDTH - ROW_GAP))
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .size(px(28.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{}", index + 1)),
            )
            .child(
                div()
                    .mt(px(14.0))
                    .text_size(px(22.0))
                    .line_height(px(28.0))
                    .font_weight(FontWeight::BOLD)
                    .child(tr_text(way.title)),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .text_size(px(15.0))
                    .line_height(px(23.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text(way.body)),
            )
            .child(
                div()
                    .mt(px(18.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.muted))
                    .child(tr_text("You say")),
            )
            .child(self.you_say_bubble(way.you_say, 14.5).mt(px(6.0)));
        let frame = div()
            .w(px(PICTURE_WIDTH))
            .h(px(PICTURE_HEIGHT))
            .rounded(px(14.0))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(if p.light {
                gpui::rgb(0x1b1d22)
            } else {
                p.raised
            }))
            .shadow_lg()
            .flex()
            .items_center()
            .justify_center()
            .child(
                img(way.picture)
                    .w(px(PICTURE_WIDTH))
                    .h(px(PICTURE_HEIGHT))
                    .object_fit(if way.contain {
                        ObjectFit::Contain
                    } else {
                        ObjectFit::Cover
                    }),
            );
        let picture = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(frame)
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text(way.caption)),
            );
        let row = div()
            .mt(px(if index == 0 { 28.0 } else { 56.0 }))
            .w_full()
            .flex()
            .items_center()
            .gap(px(ROW_GAP));
        if index % 2 == 1 {
            row.child(picture).child(text).into_any_element()
        } else {
            row.child(text).child(picture).into_any_element()
        }
    }

    /// What the user types, drawn like their own message in a chat.
    fn you_say_bubble(&self, line: &'static str, text_size: f32) -> gpui::Div {
        let p = self.palette;
        div()
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .text_size(px(text_size))
            .line_height(px(text_size + 7.0))
            .child(tr_text(line))
    }
}
