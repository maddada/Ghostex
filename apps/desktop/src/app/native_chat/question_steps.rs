//! The question keys in a chat (issue #1069): Next opens the first page or form waiting in the
//! Session Inbox (a page in its floating window, a form by scrolling the chat to it), then steps
//! that form question by question, then its "Anything else?" box, then Send. Back steps back, Up
//! and Down move between the focused question's answers, Pick picks (or ticks) the answer in focus
//! and on Send sends, and Note puts the keyboard in the note box. The question in focus wears an
//! outline in question_form.rs, and its answer a stronger edge (ask_card.rs `AskOption::stepped`).
//! A page's window steps its own questions (window/visual_page_modal/question_steps.rs).
//!
//! The user's picks are on the hotkeys (CDXC:Hotkeys 2026-12-03 DECISION in
//! packages/settings-catalog/src/hotkey_definitions.rs).

use super::{state::NativeChatView, transcript::text};
use gpui::{Context, Focusable as _, Window};
use serde_json::{Value, json};

/// Where the question keys are in a form: `slot` counts its questions, then its notes box (when
/// it takes notes), then Send.
pub(crate) struct FormStep {
    pub(super) form: String,
    pub(super) slot: usize,
    /// The answer in focus, for a question with choices.
    pub(super) answer: Option<usize>,
}

/// What a slot of a form is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FormSlot {
    Question(usize),
    Notes,
    Send,
}

fn form_slots(form: &Value) -> usize {
    let questions = form["questions"].as_array().map_or(0, Vec::len);
    questions + usize::from(form["takesNotes"] == true) + 1
}

fn form_slot(form: &Value, slot: usize) -> FormSlot {
    let questions = form["questions"].as_array().map_or(0, Vec::len);
    if slot < questions {
        FormSlot::Question(slot)
    } else if slot == questions && form["takesNotes"] == true {
        FormSlot::Notes
    } else {
        FormSlot::Send
    }
}

/// The choices of question `index`, none for a text question.
fn choice_count(form: &Value, index: usize) -> usize {
    let question = &form["questions"][index];
    if question["text"] == true {
        return 0;
    }
    question["choices"].as_array().map_or(0, Vec::len)
}

/// The answer a question opens on: its first pick, else its first answer.
fn first_answer(form: &Value, index: usize) -> Option<usize> {
    if choice_count(form, index) == 0 {
        return None;
    }
    let picked = form["drafts"][index]["indices"]
        .as_array()
        .and_then(|picked| picked.iter().filter_map(Value::as_u64).min());
    Some(picked.map_or(0, |picked| picked as usize))
}

impl NativeChatView {
    /// Runs a question key (`next`, `back`, `up`, `down`, `pick`, `note`) in this chat. False when
    /// it did nothing, so the key keeps its ordinary meaning.
    pub(crate) fn question_step_from_hotkey(
        &mut self,
        step: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A form that was sent, put off or withdrawn is done with.
        if self
            .question_step
            .as_ref()
            .is_some_and(|current| self.snapshot["questionForms"][&current.form]["state"] != "open")
        {
            self.question_step = None;
        }
        if self.question_step.is_none() {
            return step == "next" && self.open_next_waiting(window, cx);
        }
        let Some(current) = self.question_step.as_ref() else {
            return false;
        };
        let form_id = current.form.clone();
        let form = self.snapshot["questionForms"][&form_id].clone();
        let slots = form_slots(&form);
        let (slot, answer) = (current.slot.min(slots - 1), current.answer);
        match step {
            "next" | "back" => {
                let to = if step == "next" {
                    (slot + 1).min(slots - 1)
                } else {
                    slot.saturating_sub(1)
                };
                let answer = match form_slot(&form, to) {
                    FormSlot::Question(index) if to != slot => first_answer(&form, index),
                    _ if to == slot => answer,
                    _ => None,
                };
                self.question_step = Some(FormStep {
                    form: form_id.clone(),
                    slot: to,
                    answer,
                });
                // Leaving a note box hands the keyboard back to the chat box.
                if self.focused_form_box(window, cx).is_some() {
                    self.focus_composer_from_hotkey(window, cx);
                }
            }
            "up" | "down" => {
                if let FormSlot::Question(index) = form_slot(&form, slot) {
                    let count = choice_count(&form, index);
                    if count > 0 {
                        let at = answer.unwrap_or(0);
                        let at = if step == "down" {
                            (at + 1).min(count - 1)
                        } else {
                            at.saturating_sub(1)
                        };
                        if let Some(current) = self.question_step.as_mut() {
                            current.answer = Some(at);
                        }
                    }
                }
            }
            "pick" => match form_slot(&form, slot) {
                FormSlot::Question(index) => match answer {
                    Some(choice) if choice_count(&form, index) > 0 => {
                        let picked =
                            form["drafts"][index]["indices"]
                                .as_array()
                                .is_some_and(|picked| {
                                    picked
                                        .iter()
                                        .any(|value| value.as_u64() == Some(choice as u64))
                                });
                        // One of N stays picked; a pick-any question ticks and unticks.
                        if form["questions"][index]["multiple"] == true || !picked {
                            self.invoke(
                                json!({"type":"formChoice","form":form_id,"question":index,"choice":choice}),
                                cx,
                            );
                        }
                    }
                    _ => self.focus_form_box(&format!("{form_id}:{index}"), window, cx),
                },
                FormSlot::Notes => self.focus_form_box(&format!("{form_id}:notes"), window, cx),
                FormSlot::Send => {
                    if form["canSend"] == true && !self.form_images_pending(&form_id) {
                        self.invoke(json!({"type":"formSend","form":form_id}), cx);
                    }
                }
            },
            "note" => match form_slot(&form, slot) {
                FormSlot::Question(index) => {
                    self.focus_form_box(&format!("{form_id}:{index}"), window, cx)
                }
                FormSlot::Notes | FormSlot::Send => {
                    self.focus_form_box(&format!("{form_id}:notes"), window, cx)
                }
            },
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Next with nothing stepped yet: the first page or form the Session Inbox lists. A page opens
    /// in its window, which steps it from there; a form is scrolled to and stepped here.
    fn open_next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.snapshot["workDock"]["rows"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for row in rows {
            let open = &row["open"];
            if open["type"] != "openResource" {
                continue;
            }
            if open["page"]["url"]
                .as_str()
                .is_some_and(|url| !url.is_empty())
            {
                self.open_work_target(open.clone(), window, cx);
                return true;
            }
            let id = text(open, "id");
            let form = &self.snapshot["questionForms"][&id];
            // A form an ask card draws instead is answered on that card.
            if form["state"] != "open" || form["coveredByCard"] == true {
                continue;
            }
            self.question_step = Some(FormStep {
                form: id.clone(),
                slot: 0,
                answer: first_answer(form, 0),
            });
            self.invoke(json!({"type":"jumpToQuestion","id":id}), cx);
            cx.notify();
            return true;
        }
        false
    }

    /// Puts the keyboard in the form box `key` (`{form}:{question}` or `{form}:notes`).
    fn focus_form_box(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.form_inputs.get(key).map(|entry| entry.input.clone()) else {
            return;
        };
        let handle = input.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    /// The slot of form `form` the question keys have in focus, and the answer in focus there.
    pub(super) fn stepped_form_slot(&self, form: &str) -> Option<(FormSlot, Option<usize>)> {
        // The popup (resource_modal.rs) draws the same form; only the transcript's is stepped.
        if self.form_in_modal.get() {
            return None;
        }
        let current = self
            .question_step
            .as_ref()
            .filter(|step| step.form == form)?;
        let form = &self.snapshot["questionForms"][form];
        Some((form_slot(form, current.slot), current.answer))
    }
}
