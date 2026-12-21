//! A question form an agent wrote as a ```questions block, drawn where the block sits in its reply:
//! every question at once, choices picked with a click, a note or text box per question, and one
//! Send button. The rules (picks, Other, what is sent, the answered state) are the chat core's
//! (`questionForms`, packages/gx-chat-core/src/questions/forms.rs); this file only lays them out.
//!
//! CDXC:SessionChat 2026-10-11 SEE-ALSO:
//! The phone draws the same form in apps/mobile/app/src/chat/native/transcript/QuestionForm.tsx; the grammar is packages/gx-chat-core/src/transcript/question_forms.rs. Change them together.

use crate::app::native_chat::cursor::ChatCursor as _;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use super::ask_card::{
    AskBodyMotion, AskOption, CHECKLIST_GLYPH, QuestionBadge, SKIPPED_HINT, ask_color,
    ask_info_hint, question_ask_head, single_line_ask_head, single_line_press_head,
};
use super::cards::SINGLE_LINE_CARD;
use super::link_words::LinkWords;
use super::question_steps::FormSlot;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::Focusable as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px, rgb,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use serde_json::{Value, json};

/// The line that opens a marked form; the form's id follows it (`NATIVE_QUESTIONS_OPEN` in
/// packages/gx-chat-core/src/transcript/native_markdown.rs).
pub(super) const OPEN: &str = "\u{E000}questions:";
pub(super) const CLOSE: &str = "\u{E000}/questions";

/// One open form's note or text box.
pub(super) struct FormInput {
    pub(super) input: Entity<TextareaState>,
    _subscription: Subscription,
    /// The placeholder it shows, which follows the picks.
    placeholder: String,
    /// It holds the reader's text: typed into, or filled from the saved draft once.
    pub(super) settled: bool,
    /// The draft the text it shows is: the core that holds it and how many dictations it has (the
    /// form's `core` and `dictated` in the document, or a `dictationInserted` answer's), sent
    /// with each of the reader's edits.
    pub(super) core: String,
    pub(super) rev: u64,
    /// The text the core just handed it (`show_dictated` in dictation.rs), until the input has
    /// reported it: that report is not the reader's edit.
    pub(super) adopted: Option<String>,
    /// Its height when it was last painted, for `form_input_reveal_sync`.
    painted_height: Rc<Cell<f32>>,
    /// Pasted images still being saved, and why the last paste failed (form_attachments.rs).
    pub(super) pending: usize,
    pub(super) paste_error: Option<String>,
    /// Its pills, parsed from `reference_draft`, the text they were parsed from.
    pub(super) references: Vec<super::composer_references::ComposerReference>,
    pub(super) reference_draft: Option<String>,
    /// The Broadcast mode mask the references were parsed under (`composer_references::mask_key`).
    pub(super) reference_mask: Option<u64>,
}

/// The line under a broken form once Ghostex has asked the agent for it again; the phone
/// (QuestionForm.tsx) says the same.
const RESENT_NOTE: &str = "Ghostex asked the agent to send these questions again.";

fn error_color(p: &ChatAppearance) -> Hsla {
    rgb(if p.light { 0xb91c1c } else { 0xfb7185 }).into()
}

/// The form's own notes box's hint; the phone (QuestionForm.tsx) says the same.
const NOTES_PLACEHOLDER: &str = "Anything else? (optional)";

fn placeholder(question: &Value, draft: &Value) -> String {
    if question["text"] == true {
        let own = text(question, "placeholder");
        return if own.is_empty() {
            "Your answer (optional)".to_string()
        } else {
            own
        };
    }
    let has_pick = draft["indices"]
        .as_array()
        .is_some_and(|indices| !indices.is_empty());
    if has_pick {
        "Add a note (optional)".to_string()
    } else {
        "Or type your own answer".to_string()
    }
}

impl NativeChatView {
    /// Gives each open form's text boxes an input before the transcript is drawn (the segment
    /// renderer has no window to make one), keeps their placeholders in step with the picks, and
    /// drops the inputs of forms that were answered or left the transcript.
    pub(super) fn sync_form_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Holding the document's `Arc` frees `self` for the inputs without copying the forms on
        // every frame the chat draws.
        let snapshot = self.snapshot.clone();
        let forms = &snapshot["questionForms"];
        let mut wanted = HashSet::new();
        for (id, form) in forms.as_object().into_iter().flatten() {
            if form["state"] != "open" {
                continue;
            }
            for (index, question) in form["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let key = format!("{id}:{index}");
                let draft = &form["drafts"][index];
                wanted.insert(key.clone());
                let form_id = id.clone();
                self.sync_form_input(
                    key,
                    placeholder(question, draft),
                    text(draft, "other"),
                    id,
                    move |text| json!({"type":"formText","form":form_id,"question":index,"text":text}),
                    window,
                    cx,
                );
            }
            // The form's own notes box under the last question (see the SessionChat 2026-10-14
            // DECISION in packages/gx-chat-core/src/questions/forms.rs).
            if form["takesNotes"] == true {
                let key = format!("{id}:notes");
                wanted.insert(key.clone());
                let form_id = id.clone();
                self.sync_form_input(
                    key,
                    NOTES_PLACEHOLDER.to_string(),
                    text(form, "notes"),
                    id,
                    move |text| json!({"type":"formNotes","form":form_id,"text":text}),
                    window,
                    cx,
                );
            }
        }
        self.form_inputs.retain(|key, _| wanted.contains(key));
        if !self.dictated_boxes.is_empty() {
            let modal_inputs = &self.modal_form_inputs;
            self.dictated_boxes.retain(|(modal, key), _| {
                if *modal {
                    modal_inputs.contains_key(key)
                } else {
                    wanted.contains(key)
                }
            });
        }
        self.sync_form_references(false, cx);
    }

    /// One text box of an open form: made once, its placeholder kept in step, and `change` the
    /// action each edit sends.
    #[allow(clippy::too_many_arguments)]
    fn sync_form_input(
        &mut self,
        key: String,
        hint: String,
        value: String,
        form_id: &str,
        change: impl Fn(String) -> Value + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_form_input_in(false, key, hint, value, form_id, change, window, cx)
    }

    /// The text box `key` names, from the transcript's own boxes or, while the Resources modal is
    /// drawn, from the modal's (`modal_form_inputs`: made in its window, so they never share a
    /// window with the card's).
    pub(super) fn form_input_entry(&self, key: &str) -> Option<&FormInput> {
        if self.form_in_modal.get() {
            self.modal_form_inputs.get(key)
        } else {
            self.form_inputs.get(key)
        }
    }

    /// The transcript's form box that has the keyboard, by its key: where a dictation started now
    /// types its words (`aim_dictation` in dictation.rs). The Resources modal's boxes are in a
    /// window of their own, which has no microphone.
    pub(super) fn focused_form_box(&self, window: &Window, cx: &gpui::App) -> Option<String> {
        self.form_inputs
            .iter()
            .find(|(_, entry)| entry.input.read(cx).focus_handle(cx).is_focused(window))
            .map(|(key, _)| key.clone())
    }

    /// Gives the Resources modal's form its text boxes (made with the modal's `window`), and drops
    /// the ones of a form that is not open.
    pub(super) fn sync_modal_form_inputs(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.snapshot.clone();
        let form = &snapshot["questionForms"][id];
        let mut wanted = HashSet::new();
        if form["state"] == "open" {
            for (index, question) in form["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let key = format!("{id}:{index}");
                let draft = &form["drafts"][index];
                wanted.insert(key.clone());
                let form_id = id.to_string();
                self.sync_form_input_in(
                    true,
                    key,
                    placeholder(question, draft),
                    text(draft, "other"),
                    id,
                    move |text| json!({"type":"formText","form":form_id,"question":index,"text":text}),
                    window,
                    cx,
                );
            }
            if form["takesNotes"] == true {
                let key = format!("{id}:notes");
                wanted.insert(key.clone());
                let form_id = id.to_string();
                self.sync_form_input_in(
                    true,
                    key,
                    NOTES_PLACEHOLDER.to_string(),
                    text(form, "notes"),
                    id,
                    move |text| json!({"type":"formNotes","form":form_id,"text":text}),
                    window,
                    cx,
                );
            }
        }
        self.modal_form_inputs.retain(|key, _| wanted.contains(key));
        self.sync_form_references(true, cx);
    }

    pub(super) fn inputs_mut(
        &mut self,
        modal: bool,
    ) -> &mut std::collections::HashMap<String, FormInput> {
        if modal {
            &mut self.modal_form_inputs
        } else {
            &mut self.form_inputs
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_form_input_in(
        &mut self,
        modal: bool,
        key: String,
        hint: String,
        value: String,
        form_id: &str,
        change: impl Fn(String) -> Value + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The core that holds the box's draft and how many dictations the draft has, as of the
        // document this text is from.
        let form = &self.snapshot["questionForms"][form_id];
        let core = form["core"].as_str().unwrap_or_default().to_string();
        let rev = key
            .rsplit_once(':')
            .and_then(|(_, slot)| form["dictated"][slot].as_u64())
            .unwrap_or(0);
        // Before the saved draft below: the document that carries a dictation's words must not
        // fill a box nobody has typed in as if it were one (`show_dictated`).
        if self.inputs_mut(modal).contains_key(&key) {
            self.show_dictated(modal, &key, window, cx);
        }
        if let Some(entry) = self.inputs_mut(modal).get_mut(&key) {
            if entry.placeholder != hint {
                entry.placeholder = hint.clone();
                entry
                    .input
                    .update(cx, |state, cx| state.set_placeholder(hint, window, cx));
            }
            /*
            CDXC:Dictate 2026-11-11 FIX:
            GitHub PR #553 follow-up (the user's Q2280): the box learnt the core's name only as it was first filled, so after the chat core started again a box the reader had typed in still carried the old core's name, and the first key typed in it was refused (a write stamped by another core, gx-chat-core questions/dictation.rs) and undone. A document from a new core now renames the box when the box shows exactly that core's draft: nothing in it can be behind. A box showing anything else keeps the old name, so the core's refusal still hands it the draft as the core has it.
            */
            if !core.is_empty() && entry.core != core && entry.input.read(cx).value() == value {
                entry.core = core.clone();
                entry.rev = rev;
            }
            // The saved draft is read as the form appears, so its text can land after the
            // box was made; it fills the box once, never over what the reader typed.
            if !entry.settled && !value.is_empty() {
                entry.settled = true;
                entry.core = core;
                entry.rev = rev;
                entry
                    .input
                    .update(cx, |state, cx| state.set_value(value, window, cx));
            }
            return;
        }
        let settled = !value.is_empty();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .auto_text_direction(true)
                .placeholder(hint.clone())
                .default_value(value)
        });
        let typed_key = key.clone();
        let form_id = form_id.to_string();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let (value, caret) = {
                        let input = input.read(cx);
                        let value = input.value().to_string();
                        let caret = value
                            .get(..input.selected_range().end)
                            .unwrap_or(&value)
                            .encode_utf16()
                            .count();
                        (value, caret)
                    };
                    let Some(entry) = this.inputs_mut(modal).get_mut(&typed_key) else {
                        return;
                    };
                    entry.settled = true;
                    // The text the core handed the box (`show_dictated`) is not the reader's edit.
                    if entry.adopted.take().is_some_and(|adopted| adopted == value) {
                        return;
                    }
                    // `core`, `rev` and `caret` let the core keep a dictation this copy has not
                    // shown yet (`edited` in gx-chat-core's questions/dictation.rs).
                    let mut action = change(value);
                    action["core"] = json!(entry.core);
                    action["rev"] = json!(entry.rev);
                    action["caret"] = json!(caret);
                    this.invoke(action, cx)
                }
                // Ctrl+Enter (Cmd+Enter on macOS) sends the form from its note or text box.
                // Skip all has no keyboard shortcut; Shift+Enter adds a new line, and
                // Cmd/Ctrl+Shift+Enter does nothing.
                InputEvent::PressEnter {
                    secondary: true,
                    shift: false,
                } if !this.form_images_pending(&form_id) => {
                    this.invoke(json!({"type":"formSend","form":form_id}), cx)
                }
                // The modal's boxes keep the keyboard in the modal's own window.
                InputEvent::Focus if !modal => super::focus::reclaim_keyboard_focus(window),
                _ => {}
            },
        );
        self.inputs_mut(modal).insert(
            key.clone(),
            FormInput {
                input,
                _subscription: subscription,
                placeholder: hint,
                settled,
                core,
                rev,
                adopted: None,
                painted_height: Rc::new(Cell::new(0.0)),
                pending: 0,
                paste_error: None,
                references: Vec::new(),
                reference_draft: None,
                reference_mask: None,
            },
        );
        // Words that arrived while this box had no input (`dictation_inserted`).
        self.show_dictated(modal, &key, window, cx);
    }

    /// Paints nothing; placed after the transcript list so its paint reads the bounds the form's
    /// boxes were just painted with. When the focused box grew (a new line while typing) and its
    /// bottom, where the cursor is, went past the transcript's visible bottom while part of it was
    /// still on screen, the list scrolls by exactly that much so the line being typed stays in view.
    ///
    /// CDXC:SessionChat 2026-10-16 WHY: the list keeps its scroll position while a row grows, so a box at the transcript's bottom edge (the reader scrolled up) slid its newest line under the composer. Only a box that grew moves the list: typing in a box already in view, or one the reader scrolled away from, leaves the transcript alone. A list following its tail already keeps the bottom in view. The phone does the same (apps/mobile/app/src/chat/native/transcript/fieldReveal.ts).
    pub(super) fn form_input_reveal_sync(&self, p: &ChatAppearance) -> AnyElement {
        let list = self.list.clone();
        let held = self.transcript_focus_field_top.clone();
        let boxes: Vec<_> = self
            .form_inputs
            .values()
            .map(|entry| (entry.input.clone(), entry.painted_height.clone()))
            .collect();
        // Above the fade band painted over the list's last rows (composer_scroll.rs), plus a gap.
        let fade = if crate::app::helpers::window_glass_active_for(self.main_window) {
            0.0
        } else {
            24.0
        };
        let margin = px((fade + 8.0) * p.scale);
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let viewport = list.viewport_bounds();
                for (input, painted_height) in &boxes {
                    let state = input.read(cx);
                    let bounds = state.input_bounds();
                    let height = bounds.size.height.as_f32();
                    let grew = height > painted_height.get() + 0.5 && painted_height.get() > 0.0;
                    painted_height.set(height);
                    if !grew || !state.focus_handle(cx).is_focused(window) {
                        continue;
                    }
                    let visible_bottom = viewport.bottom() - margin;
                    let overflow = bounds.bottom() - visible_bottom;
                    if overflow > px(0.0) && bounds.top() < viewport.bottom() {
                        list.scroll_by(overflow);
                        // The focused field hold (scroll_bottom.rs) keeps it where this puts it.
                        if let Some(top) = held.get() {
                            held.set(Some(top - overflow));
                        }
                        window.request_animation_frame();
                    }
                }
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// The form `id` names, or its source as code when the document does not carry it (a form in
    /// a subagent's transcript).
    ///
    /// CDXC:SessionChat 2026-10-11 DECISION: User: the form takes the "Clear ask, clear answer" card (ask_card.rs) like the agent's own question card: a pink tile (amber until 2026-11-11) while it waits, a green check once it is answered (that tile replaces the old Answered chip), the agent's title over a one-line detail, and a filled send button.
    pub(super) fn question_form(
        &self,
        id: &str,
        fence: &str,
        real_fence: Option<&str>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let form = &self.snapshot["questionForms"][id];
        // The popup (resource_modal.rs) always draws its form: the skips below are about the
        // transcript, and in the popup they left only its title over an empty body (Q2783, a
        // one-click question a work item ask also tagged).
        let in_modal = self.form_in_modal.get();
        // Asked by a work item too: drawn once, as its ask card (gx-chat-core work_cards/cache.rs
        // `card_tags`).
        if form["coveredByCard"] == true && !in_modal {
            return gpui::div().into_any_element();
        }
        // Answered, with the reader's answers card right under it: that card names it (Q2995).
        if form["state"] == "answered" && !in_modal && self.answers_right_below(id) {
            return gpui::div().into_any_element();
        }
        if !form.is_object() {
            return self.text_view_real(
                format!("question-form-source:{id}"),
                fence.to_string(),
                real_fence,
                p,
                cx,
            );
        }
        let s = p.scale;
        let phase = text(form, "state");
        let enabled = phase == "open";
        let mut title = text(form, "title");
        if title.is_empty() {
            title = "Ghostex form".to_string();
        }
        let error = text(form, "error");
        if !error.is_empty() {
            let not_shown = SINGLE_LINE_CARD
                .pill(None, Some("Not shown".to_string()), error_color(p), p)
                .into_any_element();
            let head = question_ask_head(
                CHECKLIST_GLYPH,
                QuestionBadge::None,
                title,
                "These questions could not be shown".to_string(),
                vec![not_shown],
                p,
            )
            .into_any_element();
            let body = div()
                .flex()
                .flex_col()
                .gap(px(12.0 * s))
                .child(div().text_color(error_color(p)).child(error))
                // gxserver asks the agent to send the questions again (session_chat_question_resend.rs).
                .when(form["resent"].as_bool() == Some(true), |body| {
                    body.child(div().text_color(p.card_muted).child(RESENT_NOTE))
                })
                .child(self.text_view_real(
                    format!("question-form-source:{id}"),
                    fence.to_string(),
                    real_fence,
                    p,
                    cx,
                ))
                .into_any_element();
            return self.ask_card(head, Some(body), Vec::new(), None, p);
        }
        let questions = form["questions"].as_array().cloned().unwrap_or_default();
        // The form's state is a pill on the right, as "Answered" is once it folds.
        let detail = if questions.len() == 1 {
            "1 question".to_string()
        } else {
            format!("{} questions", questions.len())
        };
        // Put off For later (gx-chat-core questions/later.rs): it says so in grey instead of the
        // pink Waiting, and stays answerable.
        let later = form["later"] == true;
        let held_for = text(form, "heldFor");
        let waiting_for = format!("Waiting for {held_for}");
        let (glyph, state) = match phase.as_str() {
            "sending" => (None, "Sending…"),
            // A Ghostex Collab guest's answers the chat's owner has not approved yet.
            "held" => (Some("titlebar/clock.svg"), waiting_for.as_str()),
            "queued" => (Some("titlebar/clock.svg"), "Queued"),
            "canceled" => (Some("titlebar/x.svg"), "Canceled"),
            // The agent withdrew it (shown in the Resources modal): it takes no answer.
            "withdrawn" => (Some("titlebar/x.svg"), "Withdrawn"),
            _ if later => (Some("titlebar/clock.svg"), "For later"),
            _ => (Some("titlebar/clock.svg"), "Waiting"),
        };
        let canceled = phase == "canceled" || phase == "withdrawn";
        let state = SINGLE_LINE_CARD
            .pill(
                glyph,
                Some(state.to_string()),
                if later || canceled {
                    p.muted
                } else {
                    ask_color(p)
                },
                p,
            )
            .into_any_element();
        // In the chat a form waiting on the reader is a card that opens it floating above the chat
        // (gx-chat-core `asCard`, the SessionChat 2026-12-10 DECISION in questions/forms.rs).
        if form["asCard"] == true && !in_modal {
            return self.form_card(id, title, detail, state, p, cx);
        }
        let body = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .children(questions.iter().enumerate().map(|(index, question)| {
                self.form_question(id, index, question, &form["drafts"][index], enabled, p, cx)
            }))
            .when_some(self.form_notes(id, form, enabled, p, cx), |body, notes| {
                body.child(notes)
            })
            .into_any_element();
        if phase == "answered" {
            return self.answered_form(id, title, body, form["collapsed"] != true, p, cx);
        }
        let head = question_ask_head(
            CHECKLIST_GLYPH,
            QuestionBadge::None,
            title,
            detail,
            vec![state],
            p,
        )
        .into_any_element();
        let send_error = text(form, "sendError");
        let can_send = form["canSend"] == true;
        let status = match phase.as_str() {
            "answered" => "Sent to the agent.".to_string(),
            "queued" => {
                let queued = text(form, "queuedStatus");
                if queued.is_empty() {
                    "Queued: it goes to the agent after this turn ends.".to_string()
                } else {
                    queued
                }
            }
            "held" => format!("Sent. Waiting for {held_for} to approve your answers."),
            // gx-chat-core `questions/unreachable_retry.rs`: the answers wait for gxserver to come back.
            "sending" if form["reconnecting"] == true => {
                "Reconnecting to Ghostex… your answers go out as soon as it's back.".to_string()
            }
            "sending" => "Sending…".to_string(),
            // Removed from Chat Resources without an answer (gx-chat-core questions/later.rs).
            "canceled" => "Canceled: it takes no answer.".to_string(),
            "withdrawn" => "Withdrawn: no answer needed.".to_string(),
            _ if !send_error.is_empty() => send_error.clone(),
            // Nothing to say: the (i) icon holds the sentence about blank questions (`ask_info_hint`).
            _ => String::new(),
        };
        let status_is_hint = status.is_empty();
        let status_color = if enabled && !send_error.is_empty() {
            error_color(p)
        } else {
            p.muted
        };
        let send_label = match phase.as_str() {
            "answered" => "Sent".to_string(),
            "queued" => "Queued".to_string(),
            "held" => "Sent".to_string(),
            _ => text(form, "submit"),
        };
        let status_slot = div()
            .flex_1()
            .min_w_0()
            .text_size(px(12.5 * s))
            .line_height(px(18.0 * s))
            .text_color(status_color)
            .when(!status.is_empty(), |slot| slot.child(status))
            .when(status_is_hint, |slot| {
                slot.child(ask_info_hint(SKIPPED_HINT, p))
            })
            .into_any_element();
        let skip_prompt = enabled.then(|| skip_all_confirm_prompt(form)).flatten();
        let confirming_skip =
            enabled && skip_prompt.is_some() && self.confirm_skip_all_form.as_deref() == Some(id);
        // A canceled form has no buttons: it opens to be read and takes no answer.
        let footer = if canceled {
            vec![status_slot]
        } else if let Some(prompt) = skip_prompt.as_ref().filter(|_| confirming_skip) {
            let prompt_slot = div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.5 * s))
                .line_height(px(18.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.foreground)
                .child(prompt.clone())
                .into_any_element();
            vec![
                prompt_slot,
                self.keep_picks_button(id, p, cx),
                self.ask_primary_button(
                    SharedString::from(format!("question-form-skip-confirm:{id}")),
                    "Skip all".to_string(),
                    None,
                    None,
                    json!({"type":"formSkipAll","form":id}),
                    false,
                    p,
                    cx,
                ),
            ]
        } else {
            vec![
                status_slot,
                self.later_button(id, enabled, later, p, cx),
                self.snooze_button(id, enabled, p, cx),
                self.skip_all_button(id, enabled, skip_prompt.is_some(), p, cx),
                {
                    let send = self.ask_primary_button(
                        SharedString::from(format!("question-form-send:{id}")),
                        send_label,
                        None,
                        enabled.then(|| ("Send answers".to_string(), send_chord())),
                        json!({"type":"formSend","form":id}),
                        !can_send || self.form_images_pending(id),
                        p,
                        cx,
                    );
                    if matches!(self.stepped_form_slot(id), Some((FormSlot::Send, _))) {
                        step_outline(
                            div().relative().flex_shrink_0().child(send),
                            -4.0,
                            self.step_scroll(),
                            p,
                        )
                    } else {
                        send
                    }
                },
            ]
        };
        // CDXC:SessionChat 2026-10-11 DECISION: User: Ctrl+Enter (Cmd+Enter on macOS) presses the form's send button from anywhere in it, a note box included; the page kit (server/src/visual_pages/kit.rs) does the same. Skip all has no keyboard shortcut (2026-12-08 hotfix: Cmd/Ctrl+Shift+Enter no longer triggers Skip all).
        let send_form = id.to_string();
        div()
            .w_full()
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && this.confirm_skip_all_form.as_deref() == Some(send_form.as_str())
                {
                    this.confirm_skip_all_form = None;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                // With Alt it is the Pick key (Ctrl+Alt+Shift+Enter on Windows and Linux), not
                // Send (question_steps.rs). Shift+Enter / Cmd+Shift+Enter never triggers Skip all.
                if event.keystroke.key == "enter"
                    && super::keyboard::primary_held(&event.keystroke.modifiers)
                    && !event.keystroke.modifiers.alt
                    && !event.keystroke.modifiers.shift
                {
                    if !this.form_images_pending(&send_form) {
                        this.invoke(json!({"type":"formSend","form":send_form}), cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .child(self.ask_card(head, Some(body), footer, None, p))
            .into_any_element()
    }

    /// An answered form: one line (its question tile, title and a green "Answered" pill, the shared
    /// one-line card of cards.rs, with no chevron) that opens the read-only form below it and closes it again.
    /// Whether it is open is the core's (`collapsed`, see the SessionChat 2026-10-12 DECISION in
    /// packages/gx-chat-core/src/questions/forms.rs).
    fn answered_form(
        &self,
        id: &str,
        title: String,
        body: AnyElement,
        open: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let fold_key = format!("question-form:{id}");
        let motion = self.disclosure_frame(&fold_key, open, cx);
        let answered = SINGLE_LINE_CARD
            .pill(
                Some("titlebar/check.svg"),
                Some("Answered".to_string()),
                p.success(),
                p,
            )
            .into_any_element();
        let form_id = id.to_string();
        let close_form = form_id.clone();
        let head = single_line_press_head(
            single_line_ask_head(title, String::new(), vec![answered], p),
            SharedString::from(format!("question-form-head:{id}")),
            if open {
                "Hide the questions"
            } else {
                "Show the questions"
            },
            open || motion.is_some(),
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.invoke(json!({"type":"formToggle","form":form_id}), cx);
        }))
        .into_any_element();
        self.single_line_ask_card(
            head,
            (open || motion.is_some()).then_some(body),
            Some(AskBodyMotion {
                key: &fold_key,
                frame: motion,
            }),
            std::rc::Rc::new(move |this, cx| {
                this.invoke(json!({"type":"formToggle","form":close_form}), cx)
            }),
            p,
            cx,
        )
    }

    /// A form in the chat as one line (its question tile, title, how many questions and its state
    /// pill) that opens it floating above the chat, the popup its Inbox row's Answer opens
    /// (resource_modal.rs). The phone draws the same (QuestionForm.tsx `QuestionForm`).
    fn form_card(
        &self,
        id: &str,
        title: String,
        detail: String,
        state: AnyElement,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let form_id = id.to_string();
        let head = single_line_press_head(
            single_line_ask_head(title, detail, vec![state], p),
            SharedString::from(format!("question-form-card:{id}")),
            "Open the questions",
            false,
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.invoke(json!({"type":"openResource","id":form_id}), cx);
            cx.stop_propagation();
        }))
        .into_any_element();
        self.single_line_ask_card(head, None, None, std::rc::Rc::new(|_, _| {}), p, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn form_question(
        &self,
        id: &str,
        index: usize,
        question: &Value,
        draft: &Value,
        enabled: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let answered = self.snapshot["questionForms"][id]["state"] == "answered";
        let skipped = draft["skipped"] == true;
        // The question keys' focus (question_steps.rs).
        let (stepped_question, stepped_answer) = match self.stepped_form_slot(id) {
            Some((FormSlot::Question(stepped), answer)) if stepped == index => (true, answer),
            _ => (false, None),
        };
        let tag = text(question, "tag");
        let detail = text(question, "detail");
        let multiple = question["multiple"] == true;
        let picked: Vec<u64> = draft["indices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        let more = (!tag.is_empty()).then(|| {
            // The reference carries the question's real title (Broadcast mode masks only what
            // is drawn; the chat box masks what it draws itself).
            let title = crate::app::screenshot_mode::real_piece(
                &text(question, "title"),
                question["realTitle"].as_str(),
            );
            self.question_more_button(id, index, &tag, &title, p, cx)
        });
        let mut column = div()
            .group("native-chat-form-question")
            .flex()
            .flex_col()
            .gap(px(8.0 * s))
            .w_full()
            .min_w_0()
            .children(self.question_marker(id, &tag))
            .when(index > 0, |column| {
                column
                    .mt(px(16.0 * s))
                    .pt(px(16.0 * s))
                    .border_t_1()
                    .border_color(p.foreground.opacity(0.06))
            })
            .child(
                // CDXC:SessionChat 2026-10-11 DECISION: User picked from the looks page: a question's tag is a filled chip (no border), "b, but pls make it show like eyebrow"; and choices keep the radio or checkbox with the letter as a muted keycap on the right (look A). User (2026-10-19): "please move the Q294 to be right aligned same row as the question", so the chip sits at the right end of the title's first line and a long title wraps beside it, superseding the chip above the title. The phone (QuestionForm.tsx) and the page kit (server/src/visual_pages/kit.rs) match.
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0 * s))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.form_words(
                                format!("question-form-title:{id}:{index}"),
                                &text(question, "title"),
                                &question["titleRuns"],
                                (15.0, 22.0, p.foreground),
                                p,
                                cx,
                            )),
                    )
                    .children(more)
                    .when(!tag.is_empty(), |header| {
                        header.child(
                            div()
                                .flex_shrink_0()
                                .mt(px(2.0 * s))
                                .px(px(7.0 * s))
                                .rounded_full()
                                .bg(p.muted.opacity(0.18))
                                .font_family(super::fonts::CHAT_MONO)
                                .text_size(px(11.0 * s))
                                .line_height(px(18.0 * s))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.muted)
                                .child(tag),
                        )
                    }),
            )
            .when(!detail.is_empty(), |column| {
                column.child(self.form_words(
                    format!("question-form-detail:{id}:{index}"),
                    &detail,
                    &question["detailRuns"],
                    (13.0, 19.0, p.card_muted),
                    p,
                    cx,
                ))
            });
        if question["text"] != true {
            if multiple {
                column = column.child(
                    div()
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child("Pick any that apply."),
                );
            }
            let choices = question["choices"].as_array().cloned().unwrap_or_default();
            let row = |number: usize,
                       label: String,
                       detail: String,
                       detail_view: Option<AnyElement>,
                       recommended: bool,
                       picked: bool| {
                self.ask_option(
                    AskOption {
                        id: format!("question-form-choice:{id}:{index}:{number}").into(),
                        label,
                        detail,
                        detail_view,
                        picked,
                        multiple,
                        // The letter the reader can refer to ("do b"), as a muted keycap at the row's end.
                        key: Some(choice_letter(number)),
                        recommended,
                        enabled,
                        answered,
                        stepped: stepped_answer == Some(number),
                        action: json!({"type":"formChoice","form":id,"question":index,"choice":number}),
                    },
                    p,
                    cx,
                )
            };
            for (choice_index, choice) in choices.iter().enumerate() {
                // A label shows a link's words without its Markdown; the detail opens its links
                // (gx-chat-core questions/form_links.rs).
                let mut label = text(choice, "shownLabel");
                if label.is_empty() {
                    label = text(choice, "label");
                }
                let detail = text(choice, "detail");
                let detail_view = (choice["detailRuns"].is_array() && detail != label).then(|| {
                    self.link_words(
                        &format!("question-form-choice-detail:{id}:{index}:{choice_index}"),
                        LinkWords {
                            plain: detail.clone(),
                            runs: &choice["detailRuns"],
                            size: 13.0,
                            line_height: 19.0,
                            weight: FontWeight::NORMAL,
                            color: p.muted,
                        },
                        p,
                        cx,
                    )
                });
                column = column.child(row(
                    choice_index,
                    label,
                    detail,
                    detail_view,
                    choice["recommended"] == true,
                    picked.contains(&(choice_index as u64)),
                ));
            }
        }
        let written = text(draft, "other");
        let key = format!("{id}:{index}");
        match self.form_input_entry(&key) {
            Some(entry) if enabled => {
                column = column.child(self.form_box(&key, entry, "Note", p, cx));
            }
            _ if !written.trim().is_empty() => {
                let shown = if question["text"] == true {
                    written
                } else if picked.is_empty() {
                    format!("Other: {written}")
                } else {
                    format!("Note: {written}")
                };
                column = column.child(sent_note(shown, p));
            }
            _ if draft["otherPicked"] == true && !enabled => {
                column = column.child(sent_note("Other".to_string(), p));
            }
            _ if skipped && !enabled => {
                column = column.child(
                    div()
                        .text_size(px(13.5 * s))
                        .text_color(p.muted)
                        .child("Skipped"),
                );
            }
            _ if question["text"] == true && !enabled => {
                column = column.child(
                    div()
                        .text_size(px(13.5 * s))
                        .text_color(p.muted)
                        .child("Not answered"),
                );
            }
            _ => {}
        }
        if stepped_question {
            // Clear of the hairline that sets a later question off from the one above.
            return step_outline(
                column.relative(),
                if index > 0 { 10.0 } else { -6.0 },
                self.step_scroll(),
                p,
            );
        }
        column.into_any_element()
    }
}

impl NativeChatView {
    /// "Skip all", beside the send button while the form is open: it skips every question, whatever
    /// is picked, and sends at once (the core's `skip_all`). It is a soft-fill button (see
    /// `ask_soft_button`), and its shortcut shows in a quick tooltip rather than on the button.
    /// A question's title or description as the chat's selectable text: drag, double-click and
    /// Cmd+C select and copy it the way a message's words do, and a press there never picks an
    /// answer. Its links keep the text's own colour, underlined, as the floating ask panel's title
    /// does (dock_ask_modal.rs `title_markdown`, which escapes the words and links the runs).
    ///
    /// CDXC:SessionChat 2026-11-25 DECISION: User: "allow me to select text in the title and in
    /// the description in question forms". Drawn by the chat's Markdown view instead of word by
    /// word (link_words.rs), in the transcript and in the form's popup (resource_modal.rs) alike;
    /// the popup's view gets its own id so its selection never shares the transcript's.
    fn form_words(
        &self,
        id: String,
        words: &str,
        runs: &Value,
        (size, line_height, color): (f32, f32, Hsla),
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = if self.form_in_modal.get() {
            format!("{id}:modal")
        } else {
            id
        };
        self.text_view_look(
            id,
            super::dock_ask_modal::title_markdown(words, runs),
            &Value::Null,
            p,
            super::rich_markdown::TextLook {
                color,
                semibold: false,
                size,
                line_height,
                // The I-beam, as over a message's words.
                arrow: false,
                quiet_links: true,
            },
            cx,
        )
    }

    fn skip_all_button(
        &self,
        id: &str,
        enabled: bool,
        needs_confirm: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        if !enabled {
            return div().into_any_element();
        }
        if !needs_confirm {
            return self.ask_soft_button(
                SharedString::from(format!("question-form-skip-all:{id}")),
                "Skip all".to_string(),
                None,
                json!({"type":"formSkipAll","form":id}),
                p,
                cx,
            );
        }
        let s = p.scale;
        let (rest, hover) = if p.light { (0.07, 0.11) } else { (0.10, 0.15) };
        let hover_fill = p.foreground.opacity(hover);
        let form_id = id.to_string();
        div()
            .id(SharedString::from(format!("question-form-skip-all:{id}")))
            .role(gpui::Role::Button)
            .aria_label("Skip all")
            .h(px(28.0 * s))
            .px(px(11.0 * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
            .bg(p.foreground.opacity(rest))
            .text_color(p.foreground)
            .text_size(px(13.0 * s))
            .font_weight(FontWeight::MEDIUM)
            .child("Skip all")
            .chat_cursor_pointer()
            .hover(move |style| style.bg(hover_fill))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.confirm_skip_all_form = Some(form_id.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    fn keep_picks_button(&self, id: &str, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let (rest, hover) = if p.light { (0.07, 0.11) } else { (0.10, 0.15) };
        let hover_fill = p.foreground.opacity(hover);
        div()
            .id(SharedString::from(format!("question-form-keep-picks:{id}")))
            .role(gpui::Role::Button)
            .aria_label("Keep my picks")
            .h(px(28.0 * s))
            .px(px(11.0 * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
            .bg(p.foreground.opacity(rest))
            .text_color(p.foreground)
            .text_size(px(13.0 * s))
            .font_weight(FontWeight::MEDIUM)
            .child("Keep my picks")
            .chat_cursor_pointer()
            .hover(move |style| style.bg(hover_fill))
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_skip_all_form = None;
                cx.notify();
            }))
            .into_any_element()
    }

    /// "Snooze", beside Skip all while the form is open: the dock's lengths (1 hour, 6 hours, 24
    /// hours, 1 week) in the chat's dropdown; picking one puts the form off For later until then, when
    /// gxserver brings it back by itself (gx-chat-core questions/later.rs `snooze`). The agent is
    /// told nothing.
    ///
    /// CDXC:SessionChat 2026-11-13 DECISION:
    /// User: "add snooze to the inline page under the 3 dots menu (top). Also same, we need a snooze button for inline questions (Ghostex Forms)." The form card and its popup get Snooze next to Send and Skip all, with the dock's snooze model and lengths, so a snoozed form leaves the dock and the unanswered counts until it comes back; the page window's ⋯ menu gets the same (apps/desktop/src/app/window/visual_page_modal/more_menu.rs).
    fn snooze_button(
        &self,
        id: &str,
        enabled: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        if !enabled {
            return div().into_any_element();
        }
        let rows = [(1, "1 hour"), (6, "6 hours"), (24, "24 hours"), (168, "1 week")]
            .into_iter()
            .map(|(hours, label)| {
                json!({"label": label, "command": {"type": "snoozeQuestion", "id": id, "hours": hours}})
            })
            .collect();
        self.ask_soft_menu_button(
            SharedString::from(format!("question-form-snooze:{id}")),
            "Snooze".to_string(),
            rows,
            p,
            cx,
        )
    }

    /// "For later" while the form waits, "Back to unanswered" once it is put off
    /// (gx-chat-core questions/later.rs, where the user's decision lives).
    fn later_button(
        &self,
        id: &str,
        enabled: bool,
        later: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        if !enabled {
            return div().into_any_element();
        }
        self.ask_soft_button(
            SharedString::from(format!("question-form-later:{id}")),
            if later {
                "Back to unanswered"
            } else {
                "For later"
            }
            .to_string(),
            None,
            json!({"type": "questionForLater", "id": id, "later": !later}),
            p,
            cx,
        )
    }

    /// The form's own notes box under the last question, set off like a further question: the
    /// box while the form is open, the sent notes once it is not, nothing for a one-question form.
    fn form_notes(
        &self,
        id: &str,
        form: &Value,
        enabled: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if form["takesNotes"] != true {
            return None;
        }
        let s = p.scale;
        let key = format!("{id}:notes");
        let content = match self.form_input_entry(&key) {
            Some(entry) if enabled => self.form_box(&key, entry, "Notes", p, cx),
            _ => {
                let notes = text(form, "notes");
                if notes.trim().is_empty() {
                    return None;
                }
                sent_note(format!("Notes: {notes}"), p)
            }
        };
        let notes = div()
            .w_full()
            .min_w_0()
            .mt(px(16.0 * s))
            .pt(px(16.0 * s))
            .border_t_1()
            .border_color(p.foreground.opacity(0.06))
            .child(content);
        if matches!(self.stepped_form_slot(id), Some((FormSlot::Notes, _))) {
            return Some(step_outline(notes.relative(), 10.0, self.step_scroll(), p));
        }
        Some(notes.into_any_element())
    }
}

/// What the question keys have in focus (question_steps.rs): `element` with an outline drawn
/// `inset` px inside its edges (outside, when negative), a neutral edge that moves with the focus
/// and never a fill. Painted, not hit-tested: a plain div with no id takes no input. In the form
/// popup, `scroll` brings it into view after each step.
fn step_outline(
    element: gpui::Div,
    top_inset: f32,
    scroll: Option<super::question_steps::StepScroll>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let around = if top_inset < 0.0 { top_inset } else { -6.0 };
    element
        .child(
            div()
                .absolute()
                .top(px(top_inset * s))
                .left(px(around * s))
                .right(px(around * s))
                .bottom(px(around * s))
                .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_PANEL * s))
                .border_2()
                .border_color(p.foreground.opacity(0.42))
                .children(scroll.map(super::question_steps::StepScroll::anchor)),
        )
        .into_any_element()
}

/// Confirmation message shown before Skip all drops existing picks or typed notes on a form.
fn skip_all_confirm_prompt(form: &Value) -> Option<String> {
    let picked = form["drafts"]
        .as_array()
        .map(|drafts| {
            drafts
                .iter()
                .filter(|draft| {
                    let has_pick = draft["indices"]
                        .as_array()
                        .is_some_and(|indices| !indices.is_empty());
                    let has_text = !text(draft, "other").trim().is_empty();
                    has_pick || has_text
                })
                .count()
        })
        .unwrap_or(0);
    let has_notes = !text(form, "notes").trim().is_empty();
    if picked > 0 && has_notes {
        Some(format!(
            "Skip all and drop your {} {} and notes?",
            picked,
            if picked == 1 { "pick" } else { "picks" }
        ))
    } else if picked > 0 {
        Some(format!(
            "Skip all and drop your {} {}?",
            picked,
            if picked == 1 { "pick" } else { "picks" }
        ))
    } else if has_notes {
        Some("Skip all and drop what you typed?".to_string())
    } else {
        None
    }
}

/// The chord the Send button's tooltip names, written the way the app's tooltips write shortcuts.
fn send_chord() -> String {
    if super::keyboard::chat_mac_keys() {
        "⌘Enter".to_string()
    } else {
        "Ctrl+Enter".to_string()
    }
}

/// What the microphone in a box says while a dictation will type there; the phone
/// (QuestionForm.tsx) says the same.
const DICTATED_INTO: &str = "Your dictation goes here";

/// The size of that microphone, unscaled, and the room kept between it and the box's text.
const DICTATED_INTO_GLYPH: f32 = 13.0;
const DICTATED_INTO_GAP: f32 = 6.0;

/// A question's note box, and the form's notes box: one look. `paste` takes a pasted image
/// (form_attachments.rs). `dictated_into` marks the box a running dictation will type into: the
/// chat box's focus colour on its border and a small microphone at its right end, inside the
/// box, in room the box keeps free at all times.
///
/// CDXC:Dictate 2026-11-10 WHY: a line of words under the box was tried first; it made the form a line taller while a dictation ran, the transcript moved under the pointer, and the first press on the form's buttons was lost. Room made for the microphone only while it shows did the same to a long note, whose last word wrapped to a new line as the recording started and back as it ended. The box keeps that room whether the microphone shows or not, so only the border's colour and the microphone change.
pub(super) fn note_box(
    input: &Entity<TextareaState>,
    label: &'static str,
    paste: impl Fn(&gpui::ClipboardItem, &mut Window, &mut gpui::App) -> bool + 'static,
    dictated_into: bool,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    div()
        .relative()
        .w_full()
        .pl(px(10.0 * s))
        .pr(px((10.0 + DICTATED_INTO_GLYPH + DICTATED_INTO_GAP) * s))
        .py(px(6.0 * s))
        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
        .border_1()
        .border_color(if dictated_into {
            p.ring
        } else {
            p.input_border
        })
        .bg(if p.light { p.background } else { p.card_row })
        .when(dictated_into, |this| {
            this.child(
                div()
                    .id("dictated-into")
                    .role(gpui::Role::Status)
                    .aria_label(DICTATED_INTO)
                    .absolute()
                    // Centred on the first line (a 20px line in 6px of padding).
                    .top(px((6.0 + (20.0 - DICTATED_INTO_GLYPH) / 2.0) * s))
                    .right(px(10.0 * s))
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip(DICTATED_INTO).build(window, cx)
                    })
                    .child(
                        gpui::svg()
                            .path("titlebar/microphone.svg")
                            .size(px(DICTATED_INTO_GLYPH * s))
                            .text_color(p.muted),
                    ),
            )
        })
        .child(
            Textarea::new(input)
                .on_paste(paste)
                .aria_label(label)
                .placeholder_color(p.muted.opacity(0.75))
                .caret_color(p.foreground)
                .appearance(false)
                .bordered(false)
                .focus_bordered(false)
                .p_0()
                .line_height(px(20.0 * s))
                .text_color(p.foreground)
                .text_size(px(13.5 * s)),
        )
        .into_any_element()
}

/// A note as a sent form shows it.
fn sent_note(shown: String, p: &ChatAppearance) -> AnyElement {
    div()
        .text_size(px(13.5 * p.scale))
        .line_height(px(19.0 * p.scale))
        .text_color(p.card_muted)
        .child(shown)
        .into_any_element()
}

/// A choice's letter: a, b, c… and numbers past z.
fn choice_letter(number: usize) -> String {
    if number < 26 {
        ((b'a' + number as u8) as char).to_string()
    } else {
        (number + 1).to_string()
    }
}

impl NativeChatView {
    /// A question's ⋯, shown while the pointer is on the question: Copy reference and Reference in
    /// chat for it (gx-chat-core `item_references.rs`, CDXC:SessionChat 2026-11-25 there), named by
    /// its title, its tag in the link. Copy reference's link keeps this chat's session, so it still
    /// names this question pasted in another chat.
    fn question_more_button(
        &self,
        id: &str,
        index: usize,
        tag: &str,
        title: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        use ghostex_gx_chat_core::transcript::item_references::question_link;
        let s = p.scale;
        let tags = [tag.to_string()];
        let mut rows = Vec::new();
        if let Some(copied) = question_link(title, Some(&self.config.session_id), &tags) {
            rows.push(serde_json::json!({
                "label": "Copy reference", "iconPath": "titlebar/hash.svg",
                "command": { "type": "copyText", "text": copied },
            }));
        }
        if let Some(pill) = question_link(title, None, &tags) {
            rows.push(serde_json::json!({
                "label": "Reference in chat", "iconPath": "titlebar/quote.svg",
                "command": { "type": "appendToDraft", "text": pill, "inline": true },
            }));
        }
        div()
            .id(gpui::SharedString::from(format!(
                "question-form-more:{id}:{index}"
            )))
            .opacity(0.0)
            .group_hover("native-chat-form-question", |style| style.opacity(1.0))
            .role(gpui::Role::Button)
            .aria_label("Question actions")
            .tab_index(0)
            .focus_visible(|mut style| {
                style.opacity = Some(1.0);
                style
            })
            .size(px(22.0 * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.border.opacity(0.4)))
            .child(
                gpui::svg()
                    .path("titlebar/dots.svg")
                    .size(px(14.0 * s))
                    .text_color(p.muted),
            )
            .on_click(
                cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    chat.show_dock_row_menu(rows.clone(), event.position(), window, cx);
                }),
            )
            .into_any_element()
    }
}
