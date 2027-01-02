//! A notice of the Inbox (a secret request, an approval, a sign-in, a usage limit, a spending
//! limit) on the card its row opens: the question card's window (dock_ask_modal.rs) and frame
//! (floating_card.rs), with what the notice asks in it and its answers in the foot. The chat core
//! says which one is open (`workDock.catchUp` with `solo`); closing the window tells it, and
//! answers nothing. A secret's private field is in secret_panel.rs.
//! SEE-ALSO: gx-chat-core extras/inbox_catch_up/solo.rs, extras/notice_rows.rs (the user's decision
//! that every notice is a row with a floating card).
//!
//! CDXC:Inbox 2026-12-28 WHY:
//! A click or a number key meant for what was there before must never allow something: the card
//! takes answers 400 ms after what it asks is on screen, again for each new ask, only for a press
//! that began after that, and only while it still asks what the pressed button was drawn for.
//! Enter answers nothing, and no answer is ever selected beforehand.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::floating_card::{
    CARD_BUTTON_ROOM, CARD_PAD_X, CARD_TITLE_LINE, CARD_TITLE_SIZE, CARD_TITLE_WEIGHT, CARD_WIDTH,
    CardFrame, CardHeights, foot_wraps,
};
use super::inbox_catch_up::answers;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px,
};
use serde_json::{Value, json};
use std::cell::Cell;

/// How long what a card asks is on screen before it takes an answer.
const ARM_MS: u128 = 400;
/// How soon after it a held key repeats at the latest.
const ESCAPE_REPEAT_MS: u128 = 700;
/// The most of an answer's words its button shows; the card's text has them whole.
const LABEL_CHARS: usize = 44;
/// What stands before the ask an answer button was drawn for, in its key (`approval_armed`).
pub(super) const NOTICE_KEY: &str = "notice:";

static NOTHING: Value = Value::Null;

/// The notice on the card, and since when it can be answered.
#[derive(Default)]
pub(super) struct OpenNotice {
    /// The card's window shows a notice, not a row's own card.
    pub(super) shown: bool,
    /// The notice whose card was closed here while the core still says it is open.
    closing: Option<String>,
    /// What the card asks (`ask.seq`) the core was last told is on screen.
    told: Option<String>,
    /// What is on screen, and since when.
    seen: Option<(String, web_time::Instant)>,
    /// Whether the last press began before the card took answers.
    pressed_early: Cell<bool>,
    /// When Escape last closed a card, or repeated since (`escape_repeats`).
    escaped: Option<web_time::Instant>,
}

impl OpenNotice {
    /// Escape closes the card.
    pub(super) fn note_escape(&mut self) {
        self.escaped = Some(web_time::Instant::now());
    }

    /// Whether an Escape in the chat is still the one that closed a card, held down: it must not go
    /// on to stop the agent. The chat box never saw it go down, so its own watch takes the first
    /// repeat for a new press.
    pub(super) fn escape_repeats(&mut self) -> bool {
        let held = (self.escaped).is_some_and(|at| at.elapsed().as_millis() < ESCAPE_REPEAT_MS);
        self.escaped = held.then(web_time::Instant::now);
        held
    }
}

impl NativeChatView {
    /// The notice whose card the core says is open: a run's value with one `ask`, or `Null`.
    pub(super) fn floating_notice(&self) -> &Value {
        let value = &self.snapshot["workDock"]["catchUp"];
        let key = value["ask"]["key"].as_str();
        if value["solo"] == true && key.is_some() && self.board.notice.closing.as_deref() != key {
            value
        } else {
            &NOTHING
        }
    }

    /// After each new document: opens the card of the notice the core opened, tells it once that
    /// what it asks is on screen, and closes the card once the notice is over.
    pub(super) fn sync_notice_card(&mut self, cx: &mut Context<Self>) {
        let core = &self.snapshot["workDock"]["catchUp"];
        let open = (core["solo"] == true).then(|| text(&core["ask"], "key"));
        if self.board.notice.closing.is_some() && self.board.notice.closing != open {
            self.board.notice.closing = None;
        }
        let ask = &self.floating_notice()["ask"];
        if !ask.is_object() {
            self.board.notice.told = None;
            self.expire_early_secret();
            if self.board.notice.shown && self.board.dock_modal.is_some() {
                self.close_settled_ask(cx);
            }
            return;
        }
        // Its card goes with the pane, and the row opens it again (child_window.rs).
        if self.pane_hidden {
            return;
        }
        let key = text(ask, "key");
        let seq = text(ask, "seq");
        if !self.board.notice.shown || self.board.dock_modal.as_deref() != Some(key.as_str()) {
            self.open_dock_ask_panel(&key, cx);
            self.board.notice.shown = true;
        }
        if self.board.notice.told.as_deref() != Some(seq.as_str()) {
            self.board.notice.told = Some(seq);
            // On the next turn of the loop: this runs while a document is taken in.
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.invoke(
                        json!({"type": "inboxCatchUp", "op": "opened", "key": key}),
                        cx,
                    );
                });
            })
            .detach();
        }
    }

    /// Its row is about to open its card (again); `secret` is the request's id when it is one.
    pub(super) fn note_notice_opening(&mut self, secret: Option<String>) {
        self.board.notice.closing = None;
        match secret {
            Some(id) => self.note_secret_opening(id),
            None => self.forget_secret_opening(),
        }
    }

    /// The card's window closed or shows something else now: the core forgets the notice, which
    /// stays in the Inbox unanswered.
    pub(super) fn leave_notice(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.board.notice.shown) {
            return;
        }
        self.board.notice.seen = None;
        self.board.notice.told = None;
        self.drop_early_secret();
        let key = text(&self.floating_notice()["ask"], "key");
        if !key.is_empty() {
            self.board.notice.closing = Some(key);
            self.invoke(json!({"type": "inboxCatchUp", "op": "close"}), cx);
        }
    }

    /// The card is drawn, on screen unless its window is still being fitted (`held`).
    pub(super) fn note_card_seen(&mut self, held: bool) {
        let now = match &self.floating_notice()["ask"]["seq"] {
            Value::String(seq) if self.board.notice.shown => format!("{NOTICE_KEY}{seq}"),
            _ => self.board.dock_modal.clone().unwrap_or_default(),
        };
        if held {
            self.board.notice.seen = None;
        } else if self
            .board
            .notice
            .seen
            .as_ref()
            .is_none_or(|(seen, _)| *seen != now)
        {
            // A press still held down was meant for what stood here before.
            if self.board.notice.seen.is_some() {
                self.board.notice.pressed_early.set(true);
            }
            self.board.notice.seen = Some((now, web_time::Instant::now()));
        }
    }

    /// A press in the card's window began.
    pub(super) fn note_card_press(&mut self) {
        self.board.notice.pressed_early.set(!self.card_armed());
        // The chat box is left: nothing said or typed for a secret goes there any more.
        if self.floating_secret().is_some() {
            self.secret_request_inputs.composer_chosen = false;
        }
    }

    /// Whether the card on screen takes answers yet.
    pub(super) fn card_armed(&self) -> bool {
        self.board
            .notice
            .seen
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed().as_millis() >= ARM_MS)
    }

    /// Whether a click on an answer drawn for `drawn` (`notice:` and what the card asked) counts:
    /// see the module's note.
    pub(super) fn notice_click_counts(&self, drawn: &str) -> bool {
        self.card_armed()
            && !self.board.notice.pressed_early.get()
            && self.notice_asks(drawn)
            && (self.board.notice.seen.as_ref()).is_some_and(|(seen, _)| seen == drawn)
    }

    /// The same for Decline and Save on a secret request's card.
    pub(super) fn secret_click_counts(&self) -> bool {
        self.floating_notice()["ask"]["seq"]
            .as_str()
            .is_some_and(|seq| self.notice_click_counts(&format!("{NOTICE_KEY}{seq}")))
    }

    /// Whether the notice still asks what `drawn` stands for.
    fn notice_asks(&self, drawn: &str) -> bool {
        self.floating_notice()["ask"]["seq"]
            .as_str()
            .is_some_and(|seq| drawn.strip_prefix(NOTICE_KEY) == Some(seq))
    }

    /// The answer the number key `hotkey` gives on the card, `None` when it has none there or the
    /// card takes no answers yet.
    pub(super) fn notice_answer(&self, hotkey: &str) -> Option<Value> {
        let ask = &self.floating_notice()["ask"];
        let seen = self.board.notice.seen.as_ref()?;
        if !self.card_armed() || !self.notice_asks(&seen.0) {
            return None;
        }
        answers::by_hotkey(&ask["answers"], hotkey)
    }

    /// The notice's card, drawn in its window. `None` closes it.
    pub(super) fn notice_card(
        &mut self,
        p: &ChatAppearance,
        heights: CardHeights,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ask = self.floating_notice()["ask"].clone();
        if !ask.is_object() {
            return None;
        }
        let row = ask["row"].clone();
        let from = crate::app::screenshot_mode::masked_string(text(&ask, "from"));
        let band = self.notice_band(&row, from, p, cx);
        if row["kind"] == "secret" {
            return self.secret_panel(&row, band, p, heights, window, cx);
        }
        let s = p.scale;
        let key = format!("{NOTICE_KEY}{}", text(&ask, "seq"));
        let answers = ask["answers"].as_array().cloned().unwrap_or_default();
        let parts = self.dock_row_card_parts(
            &row,
            super::dock_row_card::RowCardLook {
                answers: answers.is_empty(),
                reply: false,
                ..super::dock_row_card::RowCardLook::PANEL
            },
            p,
            cx,
        );
        let head =
            match answers::approval_head(&ask["approval"], CARD_TITLE_SIZE, CARD_TITLE_LINE, p) {
                Some(title) => div()
                    .flex_shrink_0()
                    .px(px(CARD_PAD_X * s))
                    .pb(px(4.0 * s))
                    .child(
                        title
                            .font_weight(CARD_TITLE_WEIGHT)
                            .text_color(p.strengthened(p.prose)),
                    )
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(Self::panel_text_menu)),
                None => parts.head,
            };
        let head = self.head_with_sender(head, &row, p, cx);
        let mut body: Vec<AnyElement> = Vec::new();
        if parts.has_body {
            body.push(parts.column.into_any_element());
        }
        body.extend(self.catch_up_approval(&ask["approval"], p, cx));
        // This chat's own approval: when the agent goes on without it, and Leave it.
        body.extend(self.autopilot_card_line(
            &format!("notice:{}", text(&row, "key")),
            &row["autopilot"],
            Vec::new(),
            p,
            cx,
        ));
        body.extend(answers_explained(&answers, p));

        let busy = row["busy"] == true;
        let shown: Vec<Value> = answers
            .iter()
            .enumerate()
            .map(|(index, answer)| on_button(answer, index))
            .collect();
        let widths: Vec<f32> = shown
            .iter()
            .map(|answer| {
                let star = if answer["recommended"] == true {
                    16.0
                } else {
                    0.0
                };
                super::fonts::label_width(
                    &text(answer, "label"),
                    &p.font,
                    FontWeight::NORMAL,
                    PROSE_SIZE * s,
                    cx,
                ) / s
                    + CARD_BUTTON_ROOM
                    + star
            })
            .chain(row["reply"].is_object().then_some(40.0))
            .collect();
        let width = f32::from(window.bounds().size.width) / s;
        let mut buttons = self.work_answer_buttons(&key, &shown, busy, p, cx);
        buttons.extend(parts.buttons);
        if row["reply"].is_object() {
            if !buttons.is_empty() {
                buttons.push(super::work_cards::answers_divider(p));
            }
            buttons.push(self.dock_reply_icon(
                &key,
                &Self::reply_answer(&row["reply"], &text(&row, "replied"), busy),
                busy,
                p,
                cx,
            ));
        }
        let wraps = buttons.len() > 5 || foot_wraps(&widths, 0.0, width.min(CARD_WIDTH));
        let mut frame = CardFrame::new("notice-card", text(&row["notice"], "title"), band, head)
            .on_text_menu(cx.listener(Self::panel_text_menu))
            .foot(parts.lead, buttons, wraps);
        if !body.is_empty() {
            frame = frame.body(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.0 * s))
                    .children(body),
            );
        }
        Some(frame.draw(Some(heights), p).into_any_element())
    }

    /// The question card's band, with who asks beside the mark.
    fn notice_band(
        &self,
        row: &Value,
        from: String,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let s = p.scale;
        let (icon, color) = super::work_cards::dock_row_mark(row, p);
        let mark = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(8.0 * s))
            .child(
                div()
                    .flex_shrink_0()
                    .child(Self::panel_mark(icon, color, "", p)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(PROSE_SIZE * s))
                    .text_color(p.muted)
                    .child(from),
            )
            .into_any_element();
        let more = (!self.opened_row_menu(row).is_empty()).then(|| self.panel_more(row, p, cx));
        self.panel_band(Some(mark), text(row, "age"), more, p, cx)
    }
}

/// What picking an answer means, when its button does not say it all.
fn meaning(answer: &Value) -> (String, String) {
    let label = crate::app::screenshot_mode::masked_string(text(answer, "label"));
    let mut more = text(answer, "description");
    if more.is_empty() {
        more = text(answer, "tooltip");
    }
    let more = crate::app::screenshot_mode::masked_string(more);
    let more = if more == label { String::new() } else { more };
    (label, more)
}

/// Each answer that covers more than its button says, on a line of its own under what is asked.
pub(crate) fn answers_explained(answers: &[Value], p: &ChatAppearance) -> Option<AnyElement> {
    let s = p.scale;
    let lines: Vec<AnyElement> = answers
        .iter()
        .filter_map(|answer| {
            let (label, more) = meaning(answer);
            if more.is_empty() && label.chars().count() <= LABEL_CHARS {
                return None;
            }
            Some(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_color(p.foreground).child(label))
                    .when(!more.is_empty(), |line| {
                        line.child(div().text_color(p.card_muted).child(more))
                    })
                    .into_any_element(),
            )
        })
        .collect();
    (!lines.is_empty()).then(|| {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0 * s))
            .pt(px(4.0 * s))
            .children(lines)
            .into_any_element()
    })
}

/// An answer's words as long as its button takes them.
pub(crate) fn short_label(label: &str) -> String {
    if label.chars().count() <= LABEL_CHARS {
        return label.to_string();
    }
    let cut: String = label.chars().take(LABEL_CHARS - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// `answer` as its button in the foot takes it: its words cut to a button's length, its number key
/// in its tooltip, and off while it is being given.
fn on_button(answer: &Value, index: usize) -> Value {
    let mut button = answer.clone();
    let (label, _) = meaning(answer);
    let short = short_label(&label);
    // What it means stands in the card's text, so no "i" on the button too.
    button["description"] = Value::Null;
    button["tooltip"] = json!(label);
    button["label"] = json!(short);
    button["locked"] = json!(answer["busy"] == true);
    button["hotkey"] = json!(answers::key_of(index));
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_answer_is_cut_on_its_button_and_whole_in_its_tooltip() {
        let long = "Yes, and don't ask again for npm test commands in this folder";
        let button = on_button(&json!({ "label": long, "command": { "type": "a" } }), 1);
        assert!(text(&button, "label").chars().count() <= LABEL_CHARS);
        assert_eq!(text(&button, "tooltip"), long);
        assert_eq!(button["command"]["type"], "a");
        assert_eq!(
            text(&on_button(&json!({ "label": "Deny" }), 2), "label"),
            "Deny"
        );
    }
}
