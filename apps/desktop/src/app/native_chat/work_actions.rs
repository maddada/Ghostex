//! What a needs-you item offers, drawn once for every place it shows (the dock above the chat box,
//! the Work panel's and Columns' opened cards, cards under replies): its answers as the dock's
//! filled answer buttons, the recommended one starred, and the actions every item repeats (Reply,
//! Open, Show in chat, Dismiss, Snooze, Mention) as quiet icon buttons with a tooltip naming each.
//!
//! CDXC:Coordinators 2026-11-10 DECISION:
//! User, of an opened Work panel card (a "Yes | No" outlined pill, then outlined Reply, Show in
//! chat, Dismiss, Snooze and Mention buttons) beside the dock's filled answers: "bro these buttons
//! are ugly. please make the ones always repeated just icon buttons with a tooltip and also let's
//! please use the same look for the buttons in the list in the expanded cards and here. the buttons
//! look different between the 2 now". One component for each, so the places cannot drift apart
//! again; the fills are the neutral glass-safe ones (no black on glass).

use super::{
    appearance::ChatAppearance, chat_text_look::PROSE_SIZE, state::NativeChatView,
    tone_card::ToneButton,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use gpui_component::ElementExt as _;
use serde_json::{Value, json};

/// The button an ask's answers fold into when they do not fit on one line (`answers_dropdown`).
pub(super) const CHOOSE_ANSWER: &str = "Choices";
/// The icon of a Needs you row's Details button when opening a question or form popup: three
/// left-aligned text lines, the last one shorter (the user's pick, 2026-12-03,
/// `dock_details_button`).
pub(super) const DETAILS_ICON: &str = "titlebar/text-lines.svg";
/// The icon of a Needs you row's Open button when opening a Live page.
pub(super) const PAGE_OPEN_ICON: &str = "titlebar/external-link.svg";
/// Whether a row's `dismissLabel` marks something that asks nothing as seen (Seen on a page, All
/// seen on a group of pages), as against Dismiss: it takes the check icon in menus.
pub(super) fn is_clear_label(label: &str) -> bool {
    matches!(label, "Seen" | "All seen")
}

/// The answers dropdown's rows: each answer on its own line, the recommended one starred, a click
/// sending its command as its button does.
fn answer_menu_rows(answers: &[Value]) -> Vec<Value> {
    answers
        .iter()
        .filter(|answer| answer["command"].is_object() && answer["locked"] != true)
        .map(|answer| {
            let mut row = json!({
                "label": text(answer, "label"),
                "command": answer["command"],
                "answer": true,
                "recommended": answer["recommended"] == true,
            });
            // Its `--answer-detail`: under its name or behind its "i" (answers_menu.rs).
            if let Some(description) = answer_description(answer) {
                row["description"] = json!(description);
            }
            row
        })
        .collect()
}

/// Whether an ask's answers are ticked together in one Choices menu (`item ask --multiple`, gx-chat-core
/// extras/work_cards/actions.rs `ask_buttons`) rather than each sending itself.
pub(super) fn answers_multiple(answers: &[Value]) -> bool {
    answers.iter().any(|answer| answer["multiple"] == true)
}

/// A pick-several ask's own key (`work-ask:W5:Q12`), which its ticks are kept under, the same on
/// every surface that shows it (the dock's row, its pop-up, the Work panel's card).
fn pick_key(answers: &[Value]) -> String {
    answers
        .iter()
        .find(|answer| answer["multiple"] == true)
        .map(|answer| text(&answer["command"], "key"))
        .unwrap_or_default()
}

/// The Choices menu of a pick-several ask: a box per answer (ticked when in `ticked`), the
/// recommended ones starred, then the foot with its Send. A box only ticks; Send answers with
/// every ticked one at once (`NativeChatView::send_ask_picks`).
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// User, picking variant C "Checkboxes in the Choices menu" (question-style-page Q4933): "has to
/// be inside choices". The card keeps its one Choices button, which reads "Choices: 2" once some
/// are ticked; the menu lists the answers with a box each and "Send 2" at its foot. No summary of
/// the picks shows anywhere else (the user said no).
///
/// With tapped answers going into the chat box (`into_chat`), Send says "Put in chat" instead.
fn pick_menu_rows(
    answers: &[Value],
    ticked: &[String],
    surface: &str,
    into_chat: bool,
) -> Vec<Value> {
    let key = pick_key(answers);
    let choices: Vec<&Value> = answers
        .iter()
        .filter(|answer| answer["multiple"] == true && answer["command"].is_object())
        .collect();
    let mut rows: Vec<Value> = choices
        .iter()
        .map(|answer| {
            let label = text(answer, "label");
            let mut row = json!({
                "label": label,
                "pick": true,
                "answer": true,
                "picked": ticked.contains(&label),
                "recommended": answer["recommended"] == true,
            });
            if let Some(description) = answer_description(answer) {
                row["description"] = json!(description);
            }
            row
        })
        .collect();
    if let Some(first) = choices.first() {
        rows.push(json!({
            "pickSend": {
                "key": key,
                "surface": surface,
                "command": first["command"],
                "intoChat": into_chat,
            },
        }));
    }
    rows
}

/// The Choices button's words: "Choices", or "Choices: 2" once two are ticked (or were sent).
fn choices_label(count: usize) -> String {
    if count == 0 {
        CHOOSE_ANSWER.to_string()
    } else {
        format!("{CHOOSE_ANSWER}: {count}")
    }
}

/// A closed card's answer button's width (unscaled), as `work_compact_answers` draws it: its
/// label, 8px sides and border, then its check, reply arrow or star (`mark`).
fn compact_answer_width(label: &str, mark: f32, p: &ChatAppearance, cx: &gpui::App) -> f32 {
    (super::work_cards::dock_text_width(label, PROSE_SIZE, p, cx) + 18.0 + mark).max(34.0)
}

/// An icon button's box, and the icon in it (unscaled).
const ICON_BOX: f32 = 28.0;
const ICON_SIZE: f32 = 14.0;

/// The Next key under an Inbox row's Open page and Details tooltips: it opens the next waiting
/// page or form from anywhere (native_chat/question_steps.rs; user's pick Q5801 C "Keys in
/// tooltips", CDXC:Hotkeys 2026-12-03 DECISION in packages/settings-catalog/src/hotkey_definitions.rs).
/// No row while Next has no key.
fn with_next_waiting(
    tooltip: gpui_component::tooltip::Tooltip,
) -> gpui_component::tooltip::Tooltip {
    let keys = super::composer::hotkey_chord(Some("nextWaitingQuestion"));
    if keys.is_empty() {
        return tooltip;
    }
    tooltip.row(gpui_component::tooltip::TooltipRow::new("Next waiting").keys(keys))
}

/// A dock row's Details or Open page tooltip: the key that opens the item, then Next waiting.
fn open_item_tip(tooltip: gpui_component::tooltip::Tooltip) -> gpui_component::tooltip::Tooltip {
    with_next_waiting(tooltip.keys(super::composer::hotkey_chord(Some("inboxOpenItem"))))
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// What a picked answer's check says on hover: the words it stands for.
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User, of a ping whose picked answer filled its button over three lines: "show check mark icon
/// instead of the whole text of my answer inside the actual button which wraps (looks ugly)". An
/// answer picked here is drawn as a square check button wherever it shows (the dock, the Work
/// panel and board cards), its words only in the tooltip, so it never wraps; Reply's check
/// already worked this way.
/// SEE-ALSO: apps/mobile/app/src/chat/native/cards/workItemParts.tsx (the phone's check-only
/// answer).
pub(super) fn picked_tooltip(answer: &Value) -> String {
    let label = text(answer, "label");
    if answer["reply"].is_object() {
        format!("Replied: {label}")
    } else {
        format!("Answered: {label}")
    }
}

/// Whether an answer button draws as the check alone (`picked_tooltip`): a picked one.
pub(super) fn check_only(answer: &Value) -> bool {
    answer["picked"] == true
}

/// An answer's short description (`--answer-detail`, gx-chat-core `description` on its button),
/// `None` when it has none or is drawn as its check alone.
fn answer_description(answer: &Value) -> Option<String> {
    answer["description"]
        .as_str()
        .map(str::trim)
        .filter(|description| !description.is_empty() && !check_only(answer))
        .map(str::to_string)
}

/// The room an answer's "i" takes on its button (unscaled), 0 without a description, for the
/// width sums that decide when answers fold into Choices.
pub(super) fn answer_info_width(answer: &Value) -> f32 {
    if answer_description(answer).is_some() {
        18.0
    } else {
        0.0
    }
}

/// The small "i" at the right end of an answer button that has a description: hovering it shows
/// the description in the app's tooltip (drawn inside the window); a click on it only stops there,
/// so it never picks the answer, which the rest of the button still does.
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User: "if agent wants to explain more an option it can show an i icon on the right side of that
/// button so it can put a description there which i can hover to read more". The phone shows the
/// same "i" and opens the description on a tap.
/// SEE-ALSO: server/src/session_needs_you/answer_details.rs, apps/mobile/app/src/chat/native/cards/workItemParts.tsx.
fn answer_info_icon(
    id: gpui::SharedString,
    label: &str,
    description: String,
    size: f32,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .group("answer-info")
        .role(gpui::Role::Button)
        .aria_label(format!("About {label}: {description}"))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(px((size + 4.0) * p.scale))
        .rounded_full()
        .child(
            svg()
                .path("titlebar/info-circle.svg")
                .size(px(size * p.scale))
                .text_color(p.muted)
                .group_hover("answer-info", |style| style.text_color(p.foreground)),
        )
        .tooltip_stays_on_press()
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(description.clone()).build(window, cx)
        })
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
}

impl NativeChatView {
    /// The dock's answer button: `tone_button` at the dock's one text size (`PROSE_SIZE`, the row
    /// titles') in regular weight, not the ask cards' 13 medium.
    ///
    /// CDXC:Coordinators 2026-11-12 DECISION:
    /// User, of the phone's dock, which mixed sizes (header counts, row titles, answer buttons,
    /// ages): "ONE font size for all text in the dock", the secondary text (ages, "0/2",
    /// "need you", descriptions) a little dimmer than the primary, the button labels at normal or
    /// medium weight, not bold. The desktop dock had the same mix, so it follows.
    /// SEE-ALSO: apps/mobile/app/src/chat/native/cards/workItemParts.tsx (`buttonLabel`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dock_tone_button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        icon: Option<&'static str>,
        kind: ToneButton,
        hint: Option<String>,
        disabled: bool,
        p: &ChatAppearance,
    ) -> gpui::Stateful<gpui::Div> {
        self.tone_button(id, label, icon, kind, hint, disabled, p)
            .text_size(px(PROSE_SIZE * p.scale))
            .font_weight(gpui::FontWeight::NORMAL)
    }

    /// An ask's answers, the dock's look everywhere: one filled button each, the recommended one
    /// ending in its star, the one picked here carrying a check. `busy`: an answer is being sent,
    /// so the others wait.
    pub(super) fn work_answer_buttons(
        &self,
        key: &str,
        answers: &[Value],
        busy: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        // A pick-several ask's answers are one Choices menu with a box each, and stay one here too.
        if answers_multiple(answers) {
            let (several, rest): (Vec<Value>, Vec<Value>) = answers
                .iter()
                .cloned()
                .partition(|answer| answer["multiple"] == true);
            let mut buttons = vec![self.answers_dropdown(key, &several, busy, p, cx)];
            buttons.extend(self.work_answer_buttons(&format!("{key}:rest"), &rest, busy, p, cx));
            return buttons;
        }
        // The answer that waits in the chat box, not sent yet (gx-chat-core
        // `questions/box_answers.rs`).
        let in_box = answers
            .iter()
            .find_map(|answer| answer["command"]["ask"].as_str())
            .and_then(|tag| self.snapshot["answersInBox"][tag.to_ascii_uppercase()].as_str())
            .and_then(|words| super::inline_answers::in_box_choice(Some(&answers.to_vec()), words));
        answers
            .iter()
            .enumerate()
            .map(|(index, answer)| {
                let label = text(answer, "label");
                let picked = answer["picked"] == true;
                let locked = answer["locked"] == true;
                let row_key = key.to_string();
                let command = answer["command"].clone();
                // Reply (`reply_answer`): the reply box at the press, its words the answer.
                let reply = answer["reply"].clone();
                // The answer picked here is a check alone, its words in the tooltip
                // (`picked_tooltip`).
                if picked {
                    return self
                        .tone_square_icon_button(
                            gpui::SharedString::from(format!("work-answer:{key}:{index}")),
                            &picked_tooltip(answer),
                            "titlebar/check.svg",
                            false,
                            p,
                        )
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .into_any_element();
                }
                let icon = if reply.is_object() {
                    Some("titlebar/arrow-back-up.svg")
                } else {
                    None
                };
                let show_draft_dot = reply.is_object()
                    && reply["toChat"] != true
                    && !picked
                    && !locked
                    && self.has_reply_draft();
                let stays_open = answer["staysOpen"] == true;
                let in_box = in_box == Some(index as u64);
                self.dock_tone_button(
                    gpui::SharedString::from(format!("work-answer:{key}:{index}")),
                    &label,
                    icon,
                    if in_box {
                        ToneButton::Primary
                    } else {
                        ToneButton::Secondary
                    },
                    None,
                    (busy || locked) && !picked,
                    p,
                )
                .when(show_draft_dot, |button| {
                    button
                        .relative()
                        .child(super::reply_popover::reply_draft_dot(p))
                })
                // An approval's answer in the agent's long words keeps to the row's width.
                .when(key.starts_with("approval:"), |button| button.max_w_full())
                // A short answer's full words (an approval's "Yes" is "Yes, proceed", gx-chat-core
                // extras/dock_approvals.rs).
                .when_some(
                    answer["tooltip"]
                        .as_str()
                        .filter(|tip| !tip.is_empty() && answer["recommended"] != true)
                        .and_then(|title| {
                            crate::app::window::native_modal_kit::button_tooltip(
                                &label,
                                title,
                                &text(answer, "hotkey"),
                            )
                        }),
                    |button, tip| button.tooltip(tip),
                )
                .when(in_box, |button| {
                    button.tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip(super::question_form::IN_CHAT_BOX)
                            .build(window, cx)
                    })
                })
                .when(answer["recommended"] == true && !in_box, |button| {
                    button
                        .aria_label(format!("{label}, Recommended"))
                        .tooltip(|window, cx| {
                            crate::app::screenshot_mode::tooltip("Recommended").build(window, cx)
                        })
                        .child(
                            svg()
                                .path("titlebar/star-filled.svg")
                                .size(px(10.0 * s))
                                .flex_shrink_0()
                                .text_color(p.foreground),
                        )
                })
                .when_some(answer_description(answer), |button, description| {
                    button.child(answer_info_icon(
                        gpui::SharedString::from(format!("work-answer-info:{key}:{index}")),
                        &label,
                        description,
                        12.0,
                        p,
                    ))
                })
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        if busy || locked || !this.approval_armed(&row_key) {
                            return;
                        }
                        if reply.is_object() {
                            let at = event.position();
                            let command = json!({
                                "question": reply.clone(),
                                "at": [f32::from(at.x), f32::from(at.y)],
                            });
                            this.open_row_reply(&command, window, cx);
                        } else {
                            this.run_row_answer(&command, window, cx);
                            // Its card goes with it, as a question's does.
                            if row_key.starts_with(super::notice_card::NOTICE_KEY) && !stays_open {
                                this.close_dock_ask_modal(cx);
                            }
                        }
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    /// What an answer's button does, or its number key on the row's card (card_keys.rs).
    pub(super) fn run_row_answer(
        &mut self,
        command: &Value,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if command["type"] == "hostAction" {
            self.run_dock_host_action(command, window, cx);
        } else if command["type"] == "openCoordinatorThread" {
            self.open_work_target(command.clone(), window, cx);
        } else if command.is_object() {
            self.invoke(command.clone(), cx);
        }
    }

    /// Whether an approval's or a Collab message's row takes clicks yet: not for `APPROVAL_ARM_MS`
    /// after the row first appeared, so a click meant for the row that was there before it lands
    /// on nothing (security review of the dock rows: rows shift under the pointer, and a guest
    /// chooses when a message arrives). Every other row is always armed.
    pub(super) fn approval_armed(&self, key: &str) -> bool {
        const APPROVAL_ARM_MS: u128 = 400;
        // On a notice's own card, which has its own watch (notice_card.rs).
        if key.starts_with(super::notice_card::NOTICE_KEY) {
            return self.notice_click_counts(key);
        }
        if !key.starts_with("approval:") && !key.starts_with("collab:") {
            return true;
        }
        self.board
            .approval_seen
            .borrow()
            .get(key)
            .is_some_and(|seen| seen.elapsed().as_millis() >= APPROVAL_ARM_MS)
    }

    /// A dock row's button that opens something of the app's instead of asking the chat core
    /// (gx-chat-core extras/dock_stack.rs): Pick model opens the composer's model menu.
    pub(super) fn run_dock_host_action(
        &mut self,
        command: &Value,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if command["action"] == "pickModel" {
            self.toggle_model_menu(None, window, cx);
        }
    }

    /// An ask's answers folded into one button, for a line too short for them all (the dock's rows,
    /// an opened Work panel card): "Choices" with its arrow opens the app's dropdown, one
    /// answer a line and each whole, the recommended one starred; a click on one answers at once,
    /// as its button does. `busy`: an answer is being sent, so it waits.
    pub(super) fn answers_dropdown(
        &self,
        key: &str,
        answers: &[Value],
        busy: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let locked = busy || answers.iter().all(|answer| answer["locked"] == true);
        let multiple = answers_multiple(answers);
        let (rows, label) = if multiple {
            let ticked = self.ask_ticks(answers);
            (
                pick_menu_rows(answers, &ticked, key, self.answers_go_in_chat()),
                choices_label(ticked.len()),
            )
        } else {
            (answer_menu_rows(answers), CHOOSE_ANSWER.to_string())
        };
        let count = if multiple {
            rows.len().saturating_sub(1)
        } else {
            rows.len()
        };
        let trigger = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let painted = trigger.clone();
        self.dock_tone_button(
            gpui::SharedString::from(format!("work-answers-choose:{key}")),
            &label,
            None,
            ToneButton::Secondary,
            None,
            locked,
            p,
        )
        .aria_label(format!(
            "{label}, {}",
            ghostex_gx_protocol::plural(count, "answer", "answers")
        ))
        .child(
            svg()
                .path("titlebar/chevron-down.svg")
                .size(px(14.0 * s))
                .flex_shrink_0()
                .text_color(p.foreground),
        )
        .on_prepaint(move |bounds, _, _| painted.set(bounds))
        .on_click({
            let row_key = key.to_string();
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if !locked && this.approval_armed(&row_key) {
                    this.show_answers_menu(&row_key, rows.clone(), trigger.get(), window, cx);
                }
            })
        })
        .into_any_element()
    }

    fn answers_go_in_chat(&self) -> bool {
        self.snapshot["answersGoInChat"] == true
    }

    /// The answers ticked in a pick-several ask's Choices menu, in the order it shows them: those
    /// sent from here once it is answered (each reads `picked`), else the ones ticked so far.
    pub(super) fn ask_ticks(&self, answers: &[Value]) -> Vec<String> {
        let sent: Vec<String> = answers
            .iter()
            .filter(|answer| answer["multiple"] == true && answer["picked"] == true)
            .map(|answer| text(answer, "label"))
            .collect();
        if !sent.is_empty() {
            return sent;
        }
        let ticked = self
            .board
            .ask_picks
            .get(&pick_key(answers))
            .cloned()
            .unwrap_or_default();
        answers
            .iter()
            .map(|answer| text(answer, "label"))
            .filter(|label| ticked.contains(label))
            .collect()
    }

    /// A box ticked or cleared in a pick-several ask's Choices menu (option_menu/render.rs): kept
    /// until its Send, so the Choices button can say how many.
    pub(super) fn set_ask_ticks(&mut self, key: &str, ticked: Vec<String>, cx: &mut Context<Self>) {
        if ticked.is_empty() {
            self.board.ask_picks.remove(key);
        } else {
            self.board.ask_picks.insert(key.to_string(), ticked);
        }
        cx.notify();
    }

    /// An answer to a pick-several ask that was undone has its boxes ticked again (`ticked` on its
    /// row, gx-chat-core extras/inbox_catch_up/held.rs `picks_given_back`).
    pub(super) fn take_back_ask_ticks(&mut self, before: &Value) {
        let rows = |snapshot: &Value| snapshot["workDock"]["rows"].as_array().cloned();
        let ticked: Vec<Value> = (rows(&self.snapshot).into_iter().flatten())
            .filter(|row| row["ticked"].is_array())
            .collect();
        if ticked.is_empty() {
            return;
        }
        let known = rows(before).unwrap_or_default();
        for row in ticked {
            if (known.iter()).any(|old| old["key"] == row["key"] && old["ticked"].is_array()) {
                continue;
            }
            let labels = row["ticked"].as_array().into_iter().flatten();
            let labels = labels.filter_map(Value::as_str).map(str::to_string);
            (self.board.ask_picks).insert(text(&row, "key"), labels.collect());
        }
    }

    /// A pick-several ask's Send: one answer naming every ticked one (`picks`, in the menu's
    /// order), which the chat core records and sends as "W5 Q12: macOS, Windows"
    /// (gx-chat-core extras/coordinator_board/answers.rs `answer`). The ask's pop-up closes as an answer
    /// button's press closes it.
    pub(super) fn send_ask_picks(
        &mut self,
        send: &Value,
        picks: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if picks.is_empty() || !send["command"].is_object() {
            return;
        }
        let mut command = send["command"].clone();
        command["picks"] = json!(picks);
        self.board.ask_picks.remove(&text(send, "key"));
        self.invoke(command, cx);
        if text(send, "surface").starts_with("dock-ask:") {
            self.close_dock_ask_modal(cx);
        }
        cx.notify();
    }

    /// Reply as one more of an ask's answers, last after them in their look (`work_answer_buttons`,
    /// `work_compact_answers`): it opens the reply box, and the words sent are the ask's answer.
    /// `replied` is those words once sent from here (the button then shows them with a check);
    /// `locked` when another answer was picked.
    ///
    /// CDXC:Coordinators 2026-11-11 DECISION:
    /// User: "when there's options for a needs you question in the cards then we also need to
    /// show Reply as a button option (not a small button below) so i can click it and write
    /// whatever and it should be like picking an option (mark that ask as answered)". The small
    /// Reply icon under the row goes where this shows.
    pub(super) fn reply_answer(reply: &Value, replied: &str, locked: bool) -> Value {
        // The words it sent, cut short so the button stays a button.
        let label = match replied.chars().count() {
            // A suggestion's says Add to Chat.
            0 => match text(reply, "label").as_str() {
                "" => "Reply".to_string(),
                own => ghostex_i18n::tr(own).to_string(),
            },
            count if count > 32 => format!(
                "{}…",
                replied.chars().take(31).collect::<String>().trim_end()
            ),
            _ => replied.to_string(),
        };
        json!({
            "label": label,
            "reply": reply,
            "picked": !replied.is_empty(),
            "locked": locked || !replied.is_empty(),
        })
    }

    /// Details as an icon button beside a folded row's answer buttons, in the look of the row's
    /// Reply and a page's Open (`tone_square_icon_button`), opening the full floating details
    /// panel (`open_dock_ask_modal`).
    ///
    /// CDXC:Coordinators 2026-11-24 DECISION:
    /// User (ask-details-page, Q1 C "Answers on row + button to open details", Q2 "Details"):
    /// keep answer buttons visible on the folded row and put a Details button beside them to open
    /// the full details panel, rather than hiding answers behind an icon.
    ///
    /// CDXC:Coordinators 2026-12-03 DECISION:
    /// User picked the icon button (option A, "An icon button like Open and Reply") over the text
    /// "Details" button with its own border and fill, with the note "but use the icon u show in
    /// D": the text lines icon (`DETAILS_ICON`). Tooltip and aria label stay "Details".
    pub(super) fn dock_details_button(
        &self,
        key: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let shown = key.to_string();
        self.tone_square_icon_button_with_tip(
            gpui::SharedString::from(format!("work-row-details:{key}")),
            "Details",
            DETAILS_ICON,
            false,
            p,
            open_item_tip,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_dock_ask_modal(&shown, window, cx);
        }))
        .into_any_element()
    }

    /// A dock row's (or a Work panel Needs you card's) one action in its answers' place, as an
    /// icon button: Details for anything that opens something (a question with details, which
    /// opens its panel; a form or page, which opens itself), one icon for all of them, or Reply
    /// for a question with no preset answers. `None` when it offers neither.
    ///
    /// CDXC:Coordinators 2026-11-19 DECISION:
    /// User: "I don't like 'open' for the inline HTMLs. Let's do 'details' for those too. Let's just
    /// unify the icon details for all of them." Forms and Live pages no longer say Open or Answer.
    pub(super) fn dock_row_icon_action(
        &self,
        key: &str,
        row: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let open = row["open"].clone();
        if row["details"] == true || open.is_object() {
            let shown = key.to_string();
            let is_page = row["page"] == true && open.is_object();
            let (label, icon) = if is_page {
                ("Open page", PAGE_OPEN_ICON)
            } else {
                ("Details", DETAILS_ICON)
            };
            return Some(
                self.tone_square_icon_button_with_tip(
                    gpui::SharedString::from(format!("work-row-details:{key}")),
                    label,
                    icon,
                    false,
                    p,
                    open_item_tip,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if open.is_object() {
                        this.open_work_target(open.clone(), window, cx);
                    } else {
                        this.open_dock_ask_modal(&shown, window, cx);
                    }
                }))
                .into_any_element(),
            );
        }
        let reply = row["reply"].clone();
        if !reply.is_object() {
            return None;
        }
        Some(self.dock_reply_icon(
            &format!("{key}:reply"),
            &Self::reply_answer(&reply, &text(row, "replied"), false),
            false,
            p,
            cx,
        ))
    }

    /// Reply as an icon button (`reply_answer`'s answer): the reply box at the press; once sent from
    /// here a check, its words in the tooltip.
    pub(super) fn dock_reply_icon(
        &self,
        key: &str,
        answer: &Value,
        busy: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let picked = answer["picked"] == true;
        let locked = answer["locked"] == true;
        let reply = answer["reply"].clone();
        let label = if picked {
            format!("Replied: {}", text(answer, "label"))
        } else {
            "Reply".to_string()
        };
        self.tone_square_icon_button(
            gpui::SharedString::from(format!("work-row-reply:{key}")),
            &label,
            if picked {
                "titlebar/check.svg"
            } else {
                "titlebar/arrow-back-up.svg"
            },
            (busy || locked) && !picked,
            p,
        )
        .on_click(
            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                if busy || locked || !reply.is_object() {
                    return;
                }
                let at = event.position();
                let command = json!({
                    "question": reply.clone(),
                    "at": [f32::from(at.x), f32::from(at.y)],
                });
                this.open_row_reply(&command, window, cx);
            }),
        )
        .into_any_element()
    }

    /// The one button a dock row with no answers shows in their place, in their look: Open for a
    /// page or form (`open`), else Reply for a question with no preset answers (`reply`, the
    /// Reply popover at the press). `None` when it offers neither.
    pub(super) fn work_row_action(
        &self,
        key: &str,
        row: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let open = row["open"].clone();
        let reply = row["reply"].clone();
        // Details: the question's details and its answers are in its panel (gx-chat-core
        // `details_fields`), which a click on the row opens too.
        if row["details"] == true {
            let shown = key.to_string();
            return Some(
                self.dock_tone_button(
                    gpui::SharedString::from(format!("work-row-details:{key}")),
                    "Details",
                    Some(DETAILS_ICON),
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_dock_ask_modal(&shown, window, cx);
                }))
                .into_any_element(),
            );
        }
        // Each carries its icon, so it reads as an action and not as an answer.
        let (label, icon, id) = if open.is_object() {
            (
                // Answer while it asks something, Open for a page that only waits to be seen.
                if text(row, "openLabel") == "Answer" {
                    "Answer"
                } else {
                    "Open"
                },
                "titlebar/arrow-up-right.svg",
                format!("work-row-open:{key}"),
            )
        } else if reply.is_object() {
            (
                "Reply",
                "titlebar/arrow-back-up.svg",
                format!("work-row-reply:{key}"),
            )
        } else {
            return None;
        };
        let show_draft_dot = !open.is_object() && reply.is_object() && self.has_reply_draft();
        Some(
            self.dock_tone_button(
                gpui::SharedString::from(id),
                label,
                Some(icon),
                ToneButton::Secondary,
                None,
                false,
                p,
            )
            .when(show_draft_dot, |button| {
                button
                    .relative()
                    .child(super::reply_popover::reply_draft_dot(p))
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if open.is_object() {
                        this.open_work_target(open.clone(), window, cx);
                        return;
                    }
                    let at = event.position();
                    let command = json!({
                        "question": reply.clone(),
                        "at": [f32::from(at.x), f32::from(at.y)],
                    });
                    this.open_row_reply(&command, window, cx);
                }),
            )
            .into_any_element(),
        )
    }

    /// An ask's answers at a closed Work panel card's size: the same neutral filled buttons as
    /// [`Self::work_answer_buttons`], with less padding so the card keeps its two lines. Each gives
    /// way with an ellipsis on a narrow card rather than running past its edge; the one sent from
    /// here carries a check, and the others fade once it is answered.
    ///
    /// `room` (unscaled) is the line's width for them: past it the answers fold into one Choose an
    /// answer dropdown beside Reply, as on the dock's rows (`answers_dropdown`), so none is cut.
    pub(super) fn work_compact_answers(
        &self,
        key: &str,
        answers: &[Value],
        room: f32,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        use super::appearance::ChatFilledButton as _;
        let s = p.scale;
        let widths: Vec<f32> = answers
            .iter()
            .map(|answer| {
                // A picked answer is its check alone (`picked_tooltip`), at the button's least width.
                if check_only(answer) {
                    return 34.0;
                }
                let picked = answer["picked"] == true;
                let reply = answer["reply"].is_object();
                let mut mark = 0.0;
                if picked || reply {
                    mark += 15.0;
                }
                if answer["recommended"] == true {
                    mark += 13.0;
                }
                mark += answer_info_width(answer);
                compact_answer_width(&text(answer, "label"), mark, p, cx)
            })
            .collect();
        let gaps = |count: usize| 4.0 * count.saturating_sub(1) as f32;
        let choices: Vec<usize> = (0..answers.len())
            .filter(|index| !answers[*index]["reply"].is_object())
            .collect();
        let choices_width: f32 =
            choices.iter().map(|index| widths[*index]).sum::<f32>() + gaps(choices.len());
        let choose_width = compact_answer_width(CHOOSE_ANSWER, 15.0, p, cx);
        let multiple = answers_multiple(answers);
        let fold = multiple
            || (choices_width > choose_width
                && widths.iter().sum::<f32>() + gaps(answers.len()) > room
                && !answers.iter().any(|answer| answer["picked"] == true));
        let mut row = div()
            .flex_shrink(1.0)
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(4.0 * s));
        if fold {
            let choices: Vec<Value> = choices
                .iter()
                .map(|index| answers[*index].clone())
                .collect();
            let (rows, label, count) = if multiple {
                let ticked = self.ask_ticks(&choices);
                (
                    pick_menu_rows(&choices, &ticked, key, self.answers_go_in_chat()),
                    choices_label(ticked.len()),
                    choices.len(),
                )
            } else {
                let rows = answer_menu_rows(&choices);
                let count = rows.len();
                (rows, CHOOSE_ANSWER.to_string(), count)
            };
            let locked = choices
                .iter()
                .all(|answer| answer["locked"] == true || answer["picked"] == true)
                && multiple
                && choices.iter().any(|answer| answer["picked"] == true);
            let trigger = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
            let painted = trigger.clone();
            let row_key = key.to_string();
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "work-answers-choose-compact:{key}"
                    )))
                    .role(gpui::Role::Button)
                    .aria_label(format!(
                        "{label}, {}",
                        ghostex_gx_protocol::plural(count, "answer", "answers")
                    ))
                    .h(px(24.0 * s))
                    .px(px(8.0 * s))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.0 * s))
                    .rounded(px(7.0 * s))
                    .border(px(s))
                    .chat_filled(p.neutral_button_fills(), !rows.is_empty() && !locked)
                    .text_size(px(PROSE_SIZE * s))
                    .text_color(p.foreground)
                    .when(!locked, |this| this.chat_cursor_pointer())
                    .child(div().whitespace_nowrap().child(label))
                    .child(
                        svg()
                            .path("titlebar/chevron-down.svg")
                            .size(px(11.0 * s))
                            .flex_shrink_0()
                            .text_color(p.foreground),
                    )
                    .on_prepaint(move |bounds, _, _| painted.set(bounds))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if !locked {
                            this.show_answers_menu(
                                &row_key,
                                rows.clone(),
                                trigger.get(),
                                window,
                                cx,
                            );
                        }
                    })),
            );
        }
        for (index, answer) in answers.iter().enumerate() {
            if fold && !answer["reply"].is_object() {
                continue;
            }
            let label = text(answer, "label");
            let picked = answer["picked"] == true;
            let recommended = answer["recommended"] == true;
            let locked = answer["locked"] == true;
            let command = answer["command"].clone();
            let reply = answer["reply"].clone();
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "work-answer-compact:{key}:{index}"
                    )))
                    .role(gpui::Role::Button)
                    .aria_label(if picked {
                        picked_tooltip(answer)
                    } else if recommended {
                        format!("{label}, Recommended")
                    } else {
                        label.clone()
                    })
                    .h(px(24.0 * s))
                    .px(px(8.0 * s))
                    .flex_shrink(1.0)
                    .min_w(px(34.0 * s))
                    .flex()
                    .items_center()
                    .gap(px(4.0 * s))
                    .rounded(px(7.0 * s))
                    .border(px(s))
                    .chat_filled(p.neutral_button_fills(), !locked)
                    .text_size(px(PROSE_SIZE * s))
                    .text_color(p.foreground)
                    .when(locked && !picked, |this| this.opacity(0.4))
                    .when(picked, |this| {
                        this.child(
                            svg()
                                .path("titlebar/check.svg")
                                .size(px(11.0 * s))
                                .text_color(p.foreground),
                        )
                    })
                    .when(reply.is_object() && !picked, |this| {
                        this.child(
                            svg()
                                .path("titlebar/arrow-back-up.svg")
                                .size(px(11.0 * s))
                                .flex_shrink_0()
                                .text_color(p.foreground),
                        )
                    })
                    .when(picked, |this| {
                        let tip = picked_tooltip(answer);
                        this.justify_center().tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                        })
                    })
                    .when(!picked, |this| {
                        this.child(div().min_w_0().truncate().child(label.clone()))
                    })
                    .when(recommended && !picked, |this| {
                        this.child(
                            svg()
                                .path("titlebar/star-filled.svg")
                                .size(px(9.0 * s))
                                .flex_shrink_0()
                                .text_color(p.foreground),
                        )
                        .tooltip(|window, cx| {
                            crate::app::screenshot_mode::tooltip("Recommended").build(window, cx)
                        })
                    })
                    .when_some(answer_description(answer), |this, description| {
                        this.child(answer_info_icon(
                            gpui::SharedString::from(format!(
                                "work-answer-compact-info:{key}:{index}"
                            )),
                            &label,
                            description,
                            11.0,
                            p,
                        ))
                    })
                    .when(!locked, |this| {
                        this.chat_cursor_pointer().on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if reply.is_object() {
                                    let at = event.position();
                                    let command = json!({
                                        "question": reply.clone(),
                                        "at": [f32::from(at.x), f32::from(at.y)],
                                    });
                                    this.open_row_reply(&command, window, cx);
                                } else {
                                    this.invoke(command.clone(), cx);
                                }
                            },
                        ))
                    })
                    // A locked answer still swallows the click, so the card behind it does not
                    // take it as a click on the card.
                    .when(locked, |this| {
                        this.on_click(|_, _, cx| cx.stop_propagation())
                    }),
            );
        }
        row.into_any_element()
    }

    /// One quiet icon button: the icon in the muted colour, brighter with a soft fill on hover, its
    /// name in the tooltip and to a screen reader.
    fn work_icon_button(
        &self,
        id: String,
        icon: &'static str,
        label: &'static str,
        on: bool,
        p: &ChatAppearance,
    ) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        div()
            .id(gpui::SharedString::from(id))
            .group("work-action")
            .role(gpui::Role::Button)
            .aria_label(label)
            .tab_index(0)
            .size(px(ICON_BOX * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0 * s))
            .when(on, |this| this.bg(p.foreground.opacity(0.08)))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label).build(window, cx)
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(ICON_SIZE * s))
                    .text_color(if on { p.foreground } else { p.muted })
                    .group_hover("work-action", |style| style.text_color(p.foreground)),
            )
    }

    /// The actions an item repeats, as one row of icon buttons: Reply (`actions.reply`, the reply
    /// bubble), Open, Show in chat, Dismiss, Snooze (a dropdown of its four lengths) and
    /// Mention (`mention`, the item's reference for the chat box). Only those it offers show;
    /// `None` when it offers none. `own_menu`: the item sits in the Work panel (docked, floating or
    /// in columns), which is itself one of the chat's menus, so its Snooze lengths open as a page
    /// of the card's own menu (frosted under window glass) instead of a second chat menu that
    /// would close it.
    pub(super) fn work_action_icons(
        &self,
        key: &str,
        actions: &Value,
        mention: &str,
        own_menu: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let mut row = div().flex().flex_wrap().items_center().gap(px(2.0 * s));
        let mut any = false;
        let reply = actions["reply"].clone();
        if reply.is_object() {
            any = true;
            row = row.child(
                self.work_icon_button(
                    format!("work-reply:{key}"),
                    "titlebar/arrow-back-up.svg",
                    "Reply",
                    false,
                    p,
                )
                .on_click(cx.listener(
                    move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let at = event.position();
                        let command = json!({
                            "question": reply.clone(),
                            "at": [f32::from(at.x), f32::from(at.y)],
                        });
                        this.open_row_reply(&command, window, cx);
                    },
                )),
            );
        }
        // Dismiss reads Seen on one that asks no question (gx-chat-core's `dismissLabel`).
        let clear_label = actions["dismissLabel"]
            .as_str()
            .filter(|label| is_clear_label(label));
        let (dismiss_icon, dismiss_label): (&'static str, &'static str) = match clear_label {
            Some("All seen") => ("titlebar/check.svg", "All seen"),
            Some(_) => ("titlebar/check.svg", "Seen"),
            None => ("titlebar/x.svg", "Discard"),
        };
        for (field, icon, label) in [
            ("open", "titlebar/external-link.svg", "Open"),
            ("showInChat", "titlebar/message-share.svg", "Show in chat"),
            ("dismiss", dismiss_icon, dismiss_label),
        ] {
            let command = actions[field].clone();
            if command.is_object() {
                any = true;
                row = row.child(
                    self.work_icon_button(format!("work-{field}:{key}"), icon, label, false, p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            // A page's Open goes straight to the page (`open_work_target`).
                            this.open_work_target(command.clone(), window, cx);
                        })),
                );
            }
        }
        // Snooze opens the app's dropdown at the button with its lengths (gx-protocol snooze.rs);
        // picking one snoozes, and the row of buttons never changes.
        //
        // CDXC:Coordinators 2026-11-10 DECISION:
        // User, of the row turning into "Snooze for · 1 hour · 6 hours · 24 hours": "i don't like
        // how snooze turns to \"Snooze for\" just please show a dropdown menu instead for the
        // choices".
        if actions["snooze"]
            .as_array()
            .is_some_and(|choices| !choices.is_empty())
        {
            any = true;
            let rows = super::option_menu::snooze_rows(&actions["snooze"], None);
            let popover_key = key.to_string();
            row = row.child(
                self.work_icon_button(
                    format!("work-snooze:{key}"),
                    "modals/settings/moon.svg",
                    "Snooze",
                    false,
                    p,
                )
                .on_click(cx.listener(
                    move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let at = event.position();
                        if own_menu {
                            // A page of the card's own menu, drawn by the card's window so the
                            // floating Work card stays open, frosted under window glass and
                            // opening upward at the window's bottom (`toggle_board_card_snooze`).
                            this.toggle_board_card_snooze(&popover_key, at, window, cx);
                            return;
                        }
                        // A card in one of the chat's own windows (the floating Work card) keeps
                        // its menu inside that window.
                        let in_main = this
                            .open_main_window(cx)
                            .is_none_or(|main| main == window.window_handle());
                        if in_main {
                            this.show_chat_menu_at(rows.clone(), at, 160.0, window, cx);
                        } else {
                            this.show_chat_menu_in_window_at(rows.clone(), at, 160.0, window, cx);
                        }
                    },
                )),
            );
        }
        if !mention.is_empty() {
            any = true;
            let mention = mention.to_string();
            row = row.child(
                self.work_icon_button(
                    format!("work-mention:{key}"),
                    "titlebar/message-plus.svg",
                    "Mention",
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.insert_board_reference(&mention, cx);
                })),
            );
        }
        any.then(|| row.into_any_element())
    }
}
