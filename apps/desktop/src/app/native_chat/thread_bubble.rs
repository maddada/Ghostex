//! What a coordinator's threads did, in its chat: a bubble with a small tail beside the thread's
//! agent icon. The icon's hover names the chat and a click on it opens that chat. News, a delivery
//! the user dealt with and an answered or seen Live page all draw this way, the page with a small
//! picture of itself.
//!
//! CDXC:Coordinators 2027-01-01 SEE-ALSO: packages/gx-chat-core/src/transcript/inbox_deliveries.rs
//! (the user's decision and the words), inbox_delivery_card.rs (what a delivery opens) and
//! packages/gx-chat-core/src/transcript/quiet_view.rs (`QuietStretch::kept`: the coordinator's own
//! work goes on past a bubble).

use std::collections::HashMap;
use std::sync::Arc;

use super::{
    appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView, transcript::text,
};
use ghostex_gx_chat_core::TranscriptItem;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px,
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
const TIME_SIZE: f32 = 11.5;
/// How far the check mark reaches over the bubble's corner.
const CHECK_OUT: f32 = 6.0;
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

/// A bubble's frame, `width` for one that is as wide as its picture.
pub(super) fn frame(width: Option<f32>, p: &ChatAppearance) -> gpui::Div {
    let s = p.scale;
    div()
        .min_w_0()
        .max_w(px(MAX_WIDTH * s))
        .when_some(width, |bubble, width| bubble.w(px(width * s)))
        .rounded(px(RADIUS * s))
        .rounded_bl(px(TAIL_RADIUS * s))
        .bg(p.card_row)
        .border_1()
        .border_color(p.border)
}

/// The words in a bubble with the time at their end.
pub(super) fn words(
    lead: Option<AnyElement>,
    words: AnyElement,
    time: String,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    div()
        .flex()
        .items_end()
        .min_w_0()
        .gap(px(10.0 * s))
        .px(px(PADDING_X * s))
        .py(px(PADDING_Y * s))
        .child(
            div()
                .flex()
                .items_start()
                .flex_shrink(1.0)
                .min_w_0()
                .gap(px(8.0 * s))
                .children(lead.map(|lead| div().flex_shrink_0().pt(px(2.0 * s)).child(lead)))
                .child(div().min_w_0().child(words)),
        )
        .when(!time.is_empty(), |row| {
            row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(TIME_SIZE * s))
                    .text_color(p.muted)
                    .child(time),
            )
        })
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

/// `check` over the top right corner of `bubble`.
pub(super) fn with_check(
    bubble: AnyElement,
    check: Option<AnyElement>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    div()
        .relative()
        .flex()
        .min_w_0()
        .child(bubble)
        .children(check.map(|check| {
            div()
                .absolute()
                .top(px(-CHECK_OUT * s))
                .right(px(-CHECK_OUT * s))
                .child(check)
        }))
        .into_any_element()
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
        let bubble = if id.starts_with("step-line:") {
            self.news_bubble(&id, message, session, p, cx)
        } else {
            self.delivered_row = true;
            self.delivered_time = text(&message["delivered"], "time");
            let row = self.message_row_open(message, p, window, cx);
            self.delivered_row = false;
            row
        };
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
        frame(None, p)
            .id(SharedString::from(format!("thread-news:{id}")))
            .child(words(None, said, text(&message["delivered"], "time"), p))
            .when(session.is_object(), |bubble| {
                let command = super::inbox_delivery_card::open_thread(session);
                bubble
                    .role(gpui::Role::Button)
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(super::cards::card_hover_fill(p)))
                    .on_click(cx.listener(move |chat, _, _, cx| chat.invoke(command.clone(), cx)))
            })
            .into_any_element()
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
