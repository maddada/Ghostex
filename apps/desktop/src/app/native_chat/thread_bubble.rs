//! What a coordinator's threads did, in its chat: a bubble with a small tail beside the thread's
//! agent icon, and its time below. The icon's hover names the chat and a click on it opens that
//! chat. News, a delivery the user dealt with and an answered or seen Live page all draw this way,
//! the page with a small picture of itself. A bubble that opens something stands out a little and
//! ends in an arrow; one with nothing to open is flat.
//!
//! CDXC:Coordinators 2027-01-01 SEE-ALSO: packages/gx-chat-core/src/transcript/inbox_deliveries.rs
//! (the user's decision and the words), inbox_delivery_card.rs (what a delivery opens) and
//! packages/gx-chat-core/src/transcript/quiet_view.rs (`QuietStretch::kept`: the coordinator's own
//! work goes on past a bubble).

use std::collections::HashMap;
use std::sync::Arc;

use super::{
    appearance::ChatAppearance,
    cursor::ChatCursor as _,
    message_actions::{message_actions_row, time_words},
    state::NativeChatView,
    transcript::text,
};
use ghostex_gx_chat_core::TranscriptItem;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px, svg,
};
use serde_json::Value;

const AVATAR_SIZE: f32 = 30.0;
const LOGO_SIZE: f32 = 17.0;
const AVATAR_GAP: f32 = 9.0;
const RADIUS: f32 = 15.0;
/// The corner beside the icon.
const TAIL_RADIUS: f32 = 5.0;
const PADDING_X: f32 = 13.0;
const PADDING_Y: f32 = 8.0;
const MAX_WIDTH: f32 = 520.0;
const PICTURE_WIDTH: f32 = 300.0;
/// The line below a bubble: its time, the check mark and the ⋯.
const UNDER_HEIGHT: f32 = 22.0;
const UNDER_INSET: f32 = 4.0;
const ARROW_SIZE: f32 = 15.0;
/// How far the arrow moves under the pointer.
const ARROW_MOVES: f32 = 2.0;
pub(super) const OPEN_CHAT: &str = "Open the chat";
pub(super) const OPEN_PAGE: &str = "Open the page";
const BUBBLE_GROUP: &str = "thread-bubble";
/// Between two bubbles with nothing between them.
const BUBBLE_GAP: f32 = 9.0;

/// Whether `message` stands beside its thread's icon.
fn is_bubble(message: &Value) -> bool {
    message["delivered"]["card"].is_object()
}

fn holds_bubbles(item: &TranscriptItem) -> bool {
    match item {
        TranscriptItem::Message { message } => is_bubble(message),
        TranscriptItem::CompletedWork { artifacts, .. } => {
            artifacts.last().is_some_and(|row| is_bubble(row))
        }
        TranscriptItem::GroupedWork { turns, .. } => (turns.last())
            .and_then(|turn| turn.artifacts.last())
            .is_some_and(|row| is_bubble(row)),
        TranscriptItem::Unknown(_) => false,
    }
}

/// What a click on a bubble opens.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Opens {
    /// Something in Ghostex, as its tooltip says: a chat, a Live page, a card of the Inbox.
    Here(&'static str),
    /// A pull request.
    PullRequest,
    Nothing,
}

/// A bubble's frame, `width` for one that is as wide as its picture.
pub(super) fn frame(width: Option<f32>, opens: Opens, p: &ChatAppearance) -> gpui::Div {
    let s = p.scale;
    let bubble = div()
        .min_w_0()
        .max_w(px(MAX_WIDTH * s))
        .when_some(width, |bubble, width| bubble.w(px(width * s)))
        .rounded(px(RADIUS * s))
        .rounded_bl(px(TAIL_RADIUS * s))
        .border_1();
    if opens == Opens::Nothing {
        return bubble.bg(p.card_row).border_color(p.border);
    }
    bubble
        .group(BUBBLE_GROUP)
        .bg(raised(p))
        .border_color(p.border.blend(p.foreground.opacity(0.08)))
}

/// A bubble that can be pressed: a little above the chat.
fn raised(p: &ChatAppearance) -> gpui::Hsla {
    if p.light {
        p.card_panel
    } else {
        p.card_row.blend(p.foreground.opacity(0.05))
    }
}

/// How a bubble that opens something takes the pointer and the press.
pub(super) fn pressable(
    bubble: gpui::Stateful<gpui::Div>,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let (hover, edge) = (
        raised(p).blend(p.foreground.opacity(if p.light { 0.02 } else { 0.06 })),
        p.border.blend(p.foreground.opacity(0.3)),
    );
    let pressed = p
        .card_row
        .blend(p.foreground.opacity(if p.light { 0.06 } else { 0.0 }));
    bubble
        .role(gpui::Role::Button)
        .chat_cursor_pointer()
        .hover(move |style| style.bg(hover).border_color(edge))
        .active(move |style| style.bg(pressed).border_color(edge))
}

/// The words in a bubble, with the arrow of what they open at their end.
pub(super) fn words(
    lead: Option<AnyElement>,
    words: AnyElement,
    opens: Opens,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let (arrow, tip) = match opens {
        Opens::Here(tip) => (Some("titlebar/chevron-right.svg"), tip),
        Opens::PullRequest => (Some("titlebar/arrow-up-right.svg"), "Open the pull request"),
        Opens::Nothing => (None, ""),
    };
    let ink = p.foreground;
    div()
        .flex()
        .items_start()
        .min_w_0()
        .gap(px(8.0 * s))
        .px(px(PADDING_X * s))
        .py(px(PADDING_Y * s))
        // Its own tooltip says what it is, so the rest of the bubble has the one of the click.
        .children(lead.map(|lead| div().flex_shrink_0().pt(px(2.0 * s)).child(lead)))
        .child(
            div()
                .id("thread-bubble-opens")
                .flex()
                .items_center()
                .flex_grow_1()
                .min_w_0()
                .gap(px(10.0 * s))
                .when(!tip.is_empty(), |words| {
                    words.tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(tip).build(window, cx)
                    })
                })
                .child(div().min_w_0().child(words))
                .children(arrow.map(|arrow| {
                    svg()
                        .path(arrow)
                        .size(px(ARROW_SIZE * s))
                        .flex_shrink_0()
                        .ml_auto()
                        .relative()
                        .left(px(0.0))
                        .text_color(p.card_muted)
                        .group_hover(BUBBLE_GROUP, move |style| {
                            style.text_color(ink).left(px(ARROW_MOVES * s))
                        })
                })),
        )
        .into_any_element()
}

/// `bubble` with the line below it: its time, as under the user's own messages, the `check` of what
/// they did with it, and its ⋯, which comes and goes without moving anything.
pub(super) fn with_time(
    id: &str,
    bubble: AnyElement,
    time: String,
    check: Option<AnyElement>,
    more: Option<AnyElement>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    div()
        .flex()
        .flex_col()
        .items_start()
        .min_w_0()
        .child(bubble)
        .child(
            message_actions_row(p)
                .h(px(UNDER_HEIGHT * s))
                .pl(px(UNDER_INSET * s))
                .children((!time.is_empty()).then(|| time_words(id, time, String::new(), p)))
                .children(check)
                .children(more),
        )
        .into_any_element()
}

/// A page's picture as the top of its bubble.
pub(super) fn picture(image: Arc<gpui::Image>, aspect: f32, p: &ChatAppearance) -> AnyElement {
    let round = px((RADIUS - 1.0) * p.scale);
    div()
        .w_full()
        .aspect_ratio(aspect)
        .child(
            img(image)
                .size_full()
                .rounded_tl(round)
                .rounded_tr(round)
                .object_fit(gpui::ObjectFit::Fill),
        )
        .into_any_element()
}

/// The width of a bubble with a picture.
pub(super) fn picture_width() -> f32 {
    PICTURE_WIDTH
}

impl NativeChatView {
    /// A row a thread caused: its agent's icon, and the bubble beside it.
    pub(super) fn thread_bubble(
        &mut self,
        message: &Arc<Value>,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let id = text(message, "id");
        let sender = &message["delivered"]["card"];
        let session = &sender["pill"]["session"];
        let name = text(sender, "name");
        let avatar = div()
            .id(SharedString::from(format!("thread-avatar:{id}")))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(AVATAR_SIZE * s))
            .rounded_full()
            .bg(p.foreground.opacity(if p.light { 0.06 } else { 0.08 }))
            .aria_label(SharedString::from(format!("From {name}")))
            .child(self.agent_logo(sender, LOGO_SIZE * s, p))
            .tooltip({
                let name = SharedString::from(name);
                move |window, cx| {
                    crate::app::screenshot_mode::tooltip(name.clone()).build(window, cx)
                }
            })
            .when(session.is_object(), |avatar| {
                let command = super::inbox_delivery_card::open_thread(session);
                avatar
                    .role(gpui::Role::Button)
                    .chat_cursor_pointer()
                    .on_click(cx.listener(move |chat, _, _, cx| chat.invoke(command.clone(), cx)))
            });
        let (bubble, timed) = if id.starts_with("step-line:") {
            (self.news_bubble(&id, message, session, p, cx), true)
        } else {
            self.delivered_row = true;
            self.delivered_timed.set(false);
            self.delivered_time = text(&message["delivered"], "time");
            let row = self.message_row_open(message, p, window, cx);
            self.delivered_row = false;
            (row, self.delivered_timed.get())
        };
        // Beside the bubble, above the line with its time.
        let avatar = div()
            .flex_shrink_0()
            .when(timed, |avatar| avatar.mb(px(UNDER_HEIGHT * s)))
            .child(avatar);
        div()
            .flex()
            .items_end()
            .w_full()
            .min_w_0()
            .gap(px(AVATAR_GAP * s))
            .child(avatar)
            .child(div().flex().flex_1().min_w_0().child(bubble))
            .into_any_element()
    }

    /// One piece of news. A click opens the chat it came from.
    fn news_bubble(
        &self,
        id: &str,
        message: &Value,
        session: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut look = p.clone();
        look.prose = p.strengthened(p.primary);
        let said = self.markdown_real(
            id.to_string(),
            text(message, "text"),
            message["realText"].as_str(),
            &message["markdownReferences"],
            &look,
            cx,
        );
        let opens = if session.is_object() {
            Opens::Here(OPEN_CHAT)
        } else {
            Opens::Nothing
        };
        let bubble = frame(None, opens, p)
            .id(SharedString::from(format!("thread-news:{id}")))
            .child(words(None, said, opens, p))
            .when(opens != Opens::Nothing, |bubble| {
                let command = super::inbox_delivery_card::open_thread(session);
                pressable(bubble, p)
                    .on_click(cx.listener(move |chat, _, _, cx| chat.invoke(command.clone(), cx)))
            })
            .into_any_element();
        let time = text(&message["delivered"], "time");
        with_time(id, bubble, time, None, None, p)
    }

    /// The gap under row `index` when a bubble ends it and the next row drawn is one.
    pub(super) fn bubble_gap(
        &self,
        items: &[TranscriptItem],
        index: usize,
        p: &ChatAppearance,
    ) -> Option<f32> {
        self.next_is_a_bubble_too(items, index)
            .then_some(BUBBLE_GAP * p.scale)
    }

    fn next_is_a_bubble_too(&self, items: &[TranscriptItem], index: usize) -> bool {
        items.get(index).is_some_and(holds_bubbles)
            && self.quiet_row_shows_its_end(index)
            && (index + 1..items.len())
                .find(|row| !self.quiet_draws_nothing(*row))
                .is_some_and(|next| {
                    matches!(&items[next], TranscriptItem::Message { message } if is_bubble(message))
                        && self.quiet_day(next).is_none()
                })
    }

    /// Measures again the bubbles that got a bubble after them, or lost it: the gap under a row is
    /// the row's own.
    pub(super) fn remeasure_joined_bubbles(&mut self) {
        let items = self.items.clone();
        let mut joined: HashMap<String, bool> = HashMap::new();
        let mut changed: Vec<usize> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            if !holds_bubbles(item) {
                continue;
            }
            let id = match item {
                TranscriptItem::Message { message } => text(message, "id"),
                TranscriptItem::CompletedWork { id, .. }
                | TranscriptItem::GroupedWork { id, .. } => id.clone(),
                TranscriptItem::Unknown(_) => continue,
            };
            let joins = self.next_is_a_bubble_too(&items, index);
            if self
                .joined_bubbles
                .get(&id)
                .is_some_and(|was| *was != joins)
            {
                changed.push(index);
            }
            joined.insert(id, joins);
        }
        self.joined_bubbles = joined;
        let count = self.list.item_count();
        for index in changed.into_iter().filter(|index| *index < count) {
            self.list.remeasure_items(index..index + 1);
        }
    }
}
