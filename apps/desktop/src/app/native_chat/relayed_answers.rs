//! An approval's answers as rows: the number that answers it, the agent's or Ghostex's own words,
//! and what the answer covers under them. The thread's report in its coordinator's chat and the
//! Needs you menu show a thread's approval with them, as Catch up has its answers.
//!
//! What a row says and which card the number keys answer (`answerRows`, `keyed`) come from the
//! chat core (gx-chat-core extras/relayed_approvals.rs, which holds the user's decision).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::native_modal_kit::UI_RADIUS_PANEL;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

const LABEL_SIZE: f32 = 14.0;
const HINT_SIZE: f32 = 12.5;
const GAP: f32 = 6.0;

/// Which cards' answers this chat draws: since when each has been on screen, and which were wholly
/// in view at the last paint.
#[derive(Default)]
pub(in crate::app::native_chat) struct RelayedAnswersSeen {
    first: HashMap<String, web_time::Instant>,
    in_view: HashSet<String>,
    /// The number keys answer now, so the rows show them.
    keys: bool,
}

pub(in crate::app::native_chat) type RelayedSeen = Rc<RefCell<RelayedAnswersSeen>>;

/// One answer's row; the caller adds its click. `number` is the key that answers it, `None` where
/// no key does.
fn approval_answer_row(
    id: impl Into<SharedString>,
    choice: &Value,
    number: Option<usize>,
    enabled: bool,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    let label = crate::app::screenshot_mode::masked_string(text(choice, "label"));
    // An Inbox answer names it `description`, and a computer from before those sends only a tooltip.
    let hint = ["hint", "description", "tooltip"]
        .into_iter()
        .map(|field| text(choice, field))
        .find(|words| !words.is_empty() && *words != label)
        .map(crate::app::screenshot_mode::masked_string)
        .unwrap_or_default();
    let ink: gpui::Hsla = if text(choice, "tone") == "deny" {
        gpui::rgb(0xec5357).into()
    } else {
        p.foreground
    };
    div()
        .id(id.into())
        .role(gpui::Role::Button)
        .aria_label(if hint.is_empty() {
            label.clone()
        } else {
            format!("{label}. {hint}")
        })
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(10.0 * s))
        .px(px(10.0 * s))
        .py(px(7.0 * s))
        .rounded(px(UI_RADIUS_PANEL * s))
        .border_1()
        .border_color(p.foreground.opacity(0.12))
        .bg(p.foreground.opacity(0.05))
        .when(!enabled, |row| row.opacity(0.5))
        .when(enabled, |row| {
            row.chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.1)))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(LABEL_SIZE * s))
                        .line_height(px(20.0 * s))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(ink)
                        .child(label),
                )
                .when(!hint.is_empty(), |words| {
                    words.child(
                        div()
                            .text_size(px(HINT_SIZE * s))
                            .line_height(px(17.0 * s))
                            .text_color(p.card_muted)
                            .child(hint),
                    )
                }),
        )
        // At the row's end, as the thread's own card has it (`ask_option`).
        .when_some(number, |row, number| {
            row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.0 * s))
                    .text_color(p.muted)
                    .child(number.to_string()),
            )
        })
}

impl NativeChatView {
    /// Every render: forgets what was in view, which the paint after it says again, and the cards
    /// that are gone.
    pub(super) fn note_relayed_answers(&mut self, window: &gpui::Window, cx: &gpui::App) {
        // A question on this chat's own card, or its terminal's numbered rows, take the digits.
        let own = (self.snapshot["questionCard"]["visible"] == true
            && self.snapshot["prompt"]["kind"] == "question")
            || (self.snapshot["noticeVisible"] == true
                && self.snapshot["terminalNotice"]["numbered"] == true
                && self.approval_in_dock() != "notice");
        let keys = !own && self.number_keys_answer(window, cx);
        let open: HashSet<String> = self
            .relayed_cards()
            .iter()
            .filter(|card| card["open"] == true)
            .map(|card| text(card, "key").to_string())
            .collect();
        let mut seen = self.board.relayed_seen.borrow_mut();
        seen.keys = keys;
        seen.in_view.clear();
        seen.first.retain(|key, _| open.contains(key));
    }

    /// Whether a card's answers take a click or a key yet: not in the moment after they appeared,
    /// so one meant for what stood there before answers nothing (`approval_armed`'s rule).
    fn relayed_armed(&self, key: &str) -> bool {
        const ARM_MS: u128 = 400;
        self.board
            .relayed_seen
            .borrow()
            .first
            .get(key)
            .is_some_and(|since| since.elapsed().as_millis() >= ARM_MS)
    }

    /// A number key's answer to the card that waits longest, `None` unless its rows show the
    /// numbers and all of them are in view: nothing is answered that is not on screen.
    pub(super) fn relayed_key_answer(&self, digit: usize) -> Option<Value> {
        let card = self
            .relayed_cards()
            .iter()
            .find(|card| card["open"] == true && card["keyed"] == true)?;
        let key = text(card, "key");
        let ready = {
            let seen = self.board.relayed_seen.borrow();
            seen.keys && seen.in_view.contains(key.as_str())
        };
        let choice = digit.checked_sub(1)?;
        (ready
            && card["answerRows"] == true
            && card["busy"] != true
            && self.relayed_armed(&key)
            && card["choices"].get(choice).is_some())
        .then(|| json!({"type": "answerRelayedApproval", "key": key, "choice": choice}))
    }

    /// A card's answers: rows where it has them (`answerRows`), its small buttons otherwise.
    pub(super) fn relayed_answers(
        &self,
        card: &Value,
        place: &'static str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        if card["answerRows"] != true {
            return self.board_relay_buttons(
                card,
                super::coordinator_board::CHIP_SIZE,
                true,
                p,
                cx,
            );
        }
        let s = p.scale;
        let key = text(card, "key").to_string();
        let busy = card["busy"] == true;
        let numbered = card["keyed"] == true && self.board.relayed_seen.borrow().keys;
        self.board
            .relayed_seen
            .borrow_mut()
            .first
            .entry(key.clone())
            .or_insert_with(web_time::Instant::now);
        let rows: Vec<AnyElement> = card["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, choice)| {
                let action = json!({"type": "answerRelayedApproval", "key": key, "choice": index});
                let card_key = key.clone();
                approval_answer_row(
                    format!("relay-answer:{place}:{key}:{index}"),
                    choice,
                    (numbered && index < 9).then_some(index + 1),
                    !busy,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !busy && this.relayed_armed(&card_key) {
                        this.invoke(action.clone(), cx);
                    }
                }))
                .into_any_element()
            })
            .collect();
        let seen = self.board.relayed_seen.clone();
        let list = div()
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(GAP * s))
            .children(rows)
            .child(
                gpui::canvas(
                    move |rows, window, _| {
                        let view = window.content_mask().bounds;
                        if rows.size.height > px(0.0)
                            && rows.top() >= view.top() - px(1.0)
                            && rows.bottom() <= view.bottom() + px(1.0)
                        {
                            seen.borrow_mut().in_view.insert(key);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        list.into_any_element()
    }

    /// The rows' height (unscaled) in a card `width` wide, for the menus that size themselves.
    pub(super) fn relayed_answers_height(card: &Value, width: f32) -> f32 {
        let per_line = ((width - 46.0) / 6.2).max(20.0);
        let lines = |words: &str| (words.chars().count() as f32 / per_line).ceil();
        card["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|choice| {
                let label = lines(&text(choice, "label")).max(1.0) * 20.0;
                label + lines(&text(choice, "hint")) * 17.0 + 16.0 + GAP
            })
            .sum()
    }
}
