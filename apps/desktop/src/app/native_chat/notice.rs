use super::tone_card::{ToneBodyMotion, ToneButton, ToneCardParts, tone_look};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use serde_json::{Value, json};

/// A card's words in the reader's language, and how to draw them: the chat core's own spans
/// (`display`) are for the words as they were sent.
fn sent_words<'a>(
    notice: &'a serde_json::Value,
    key: &str,
    display: &str,
) -> (String, &'a serde_json::Value) {
    let sent = text(notice, key);
    let words = ghostex_i18n::tr_sent(&sent);
    let display = if words == sent {
        &notice[display]
    } else {
        &serde_json::Value::Null
    };
    (words, display)
}

impl NativeChatView {
    /// CDXC:SessionChat 2026-10-11 DECISION: User picked the proposed notices design: a notice is a tone card (tone_card.rs) washed in the tone the chat core gives it, with its actions in the footer (the account switch first and filled, Terminal view beside it, Dismiss quiet at the right end); this supersedes the 2026-09-16 rule that notices are the shared status card. The `/resume` picker, pass-through and side-question cards keep their own shells. User (2026-09-16): no "Selected in terminal" badge on any picker row, in any state.
    pub(crate) fn render_notice(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let snapshot = self.snapshot.clone();
        let notice = &snapshot["terminalNotice"];
        if !notice["signInCode"].is_object() || snapshot["noticeVisible"] != true {
            self.sign_in_code.field = None;
        }
        if !notice.is_object() || snapshot["noticeVisible"] != true {
            self.terminal_dialog_input = None;
            self.terminal_picker_input = None;
            return None;
        }
        // A Ghostex Collab guest sees what the agent asks, never its answers: only the owner
        // answers a prompt (gxserver refuses a guest's answer too).
        if self.collab_guest() {
            let waiting = text(&snapshot["collab"], "waitingForOwner");
            let title = [
                text(notice, "title"),
                text(notice, "label"),
                text(notice, "kind"),
            ]
            .into_iter()
            .find(|value| !value.is_empty())
            .unwrap_or_else(|| "The agent is asking something".to_string());
            return Some(self.tone_card(
                ToneCardParts {
                    look: tone_look("wait", p),
                    title,
                    detail: waiting,
                    trailing: Vec::new(),
                    body: Vec::new(),
                    footer_start: Vec::new(),
                    footer_note: None,
                    footer_end: Vec::new(),
                },
                None,
                None,
                p,
            ));
        }
        if notice["dialog"]["presentation"]["picker"].is_object() {
            self.terminal_dialog_input = None;
            return Some(self.terminal_picker_card(notice, p, window, cx));
        }
        self.terminal_picker_input = None;
        if notice["passthrough"].is_object() {
            return Some(self.passthrough_card(notice, p, window, cx));
        }
        let key = format!(
            "notice:{}:{}",
            text(notice, "kind"),
            text(notice, "detectedAt")
        );
        let choices = notice["choices"].as_array().cloned().unwrap_or_default();
        let answerable = !choices.is_empty();
        // An answered approval waits here, dimmed and held, until its prompt is gone
        // (`approvalPending`, the chat core's questions/pending_approval.rs).
        let pending = snapshot["approvalPending"]["card"] == "notice";
        let held = pending || snapshot["questionCard"]["busy"] == true;
        // A tabbed Claude panel with option rows (`/plugin`'s install scope) shows its details
        // above the rows and never folds them away (terminal_prompts.rs `highlighted_row`).
        let panel = notice["dialog"]["presentation"]["blocks"]
            .as_array()
            .is_some_and(|blocks| !blocks.is_empty());
        // A live dialog's rows are numbered choices that open with the card (dialog_rows.rs).
        let numbered = notice["numbered"] == true;
        let foldable = answerable && !panel && !numbered;
        let collapsed = foldable && !self.expanded.contains(&key);
        // The card keeps its collapsed choices while shut, so an opening body grows from their
        // height rather than from nothing.
        let motion = foldable
            .then(|| self.disclosure_frame(&key, !collapsed, cx))
            .flatten();
        let body_key = key.clone();
        // CDXC:SessionChat 2026-09-07 DECISION: User: the rate-limit picker already has clickable options, so omit its redundant Previous/Next/Confirm/Cancel controls and terminal footer.
        let rate_limit = choices.iter().any(|choice| {
            text(choice, "label").starts_with("Wait here, then continue automatically")
        });
        let mut body = Vec::new();
        // The notice's own actions lead the footer; a live dialog's buttons and Dismiss sit at its
        // right end.
        let mut actions = Vec::new();
        let mut footer_end = Vec::new();
        if notice["dialog"].is_object()
            && !numbered
            && notice["dialog"]["rows"]
                .as_array()
                .is_some_and(Vec::is_empty)
        {
            if notice["dialog"]["presentation"]["sideQuestion"].is_object() {
                self.terminal_dialog_input = None;
                return Some(self.side_question_card(notice, p, window, cx));
            }
            let (mut body, mut actions) =
                self.render_terminal_dialog(&notice["dialog"], p, window, cx);
            // A refused answer says why, and the card can then be closed (`dismiss_notice`).
            if let Some(error) = snapshot["noticeError"].as_str() {
                body.push(
                    div()
                        .id("terminal-dialog-error")
                        .role(gpui::Role::Alert)
                        .text_size(px(14.0 * p.scale))
                        .line_height(px(19.25 * p.scale))
                        .text_color(p.card_muted)
                        .child(error.to_owned())
                        .into_any_element(),
                );
                actions.push(
                    self.tone_button(
                        "dismiss-notice",
                        "Dismiss",
                        None,
                        ToneButton::Secondary,
                        None,
                        false,
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.invoke(json!({"type":"dismissNotice"}), cx)
                    }))
                    .into_any_element(),
                );
            }
            // "Ready to code?" with "Tell Claude what to change" highlighted: the plan the
            // feedback is about stays readable above the field.
            if notice["plan"].is_object() {
                let plan = &notice["plan"];
                body.insert(
                    0,
                    self.side_answer_body(
                        format!("ready-to-code-plan:{key}"),
                        text(plan, "markdown"),
                        plan["realMarkdown"].as_str(),
                        &plan["references"],
                        Some(window.viewport_size().height.as_f32() * 0.55),
                        p,
                        cx,
                    ),
                );
            }
            let copy_title = text(&notice["dialog"]["presentation"]["copy"], "title");
            let panel_title = text(&notice["dialog"]["presentation"], "title");
            return Some(self.tone_card(
                ToneCardParts {
                    look: tone_look(&text(notice, "tone"), p),
                    title: if !copy_title.is_empty() {
                        copy_title
                    } else if !panel_title.is_empty() {
                        panel_title
                    } else {
                        text(&notice["dialog"], "title")
                    },
                    detail: String::new(),
                    trailing: Vec::new(),
                    body,
                    footer_start: Vec::new(),
                    footer_note: None,
                    footer_end: actions,
                },
                None,
                None,
                p,
            ));
        }
        if panel && !rate_limit {
            let (dialog_body, dialog_actions) =
                self.render_terminal_dialog(&notice["dialog"], p, window, cx);
            body.extend(dialog_body);
            footer_end.extend(dialog_actions);
        }
        // A permission prompt read whole (`approval` in the chat core) says what it asks itself.
        let approval = notice["approval"].is_object();
        if approval {
            body.extend(self.permission_details(&notice["approval"], collapsed, &key, p, cx));
            if let Some(line) = notice["autoBlockAt"]
                .as_str()
                .and_then(|at| super::tone_card::auto_block_line(at, p))
            {
                body.push(line);
            }
        }
        // The plan "Ready to code?" asks to approve, whole: Claude's pane shows only a screenful of
        // it (`plan` in the chat core's questions/document.rs).
        if !collapsed && notice["plan"].is_object() {
            let plan = &notice["plan"];
            body.push(self.side_answer_body(
                format!("ready-to-code-plan:{key}"),
                text(plan, "markdown"),
                plan["realMarkdown"].as_str(),
                &plan["references"],
                Some(window.viewport_size().height.as_f32() * 0.55),
                p,
                cx,
            ));
        }
        if !collapsed && !panel && !approval && notice["detail"].is_string() {
            let (detail_text, detail_display) = sent_words(notice, "detail", "detailDisplay");
            body.push(
                div()
                    .line_height(px(19.6 * p.scale))
                    .child(super::approval_text::render_inline(
                        detail_display,
                        &detail_text,
                        p,
                    ))
                    .into_any_element(),
            );
        }
        // The command a collapsed approval card is asking to run (`collapsedDetail` in the chat core),
        // drawn open on a card that never folds (`collapsedDetailAlways`: a Hermes approval answers
        // with buttons, not choices).
        if (collapsed || notice["collapsedDetailAlways"] == true)
            && notice["collapsedDetail"].is_string()
        {
            let detail_text = text(notice, "collapsedDetail");
            let detail_display = &notice["collapsedDetailDisplay"];
            let detail_key = format!("notice-collapsed-detail:{key}");
            let detail_open = self.expanded.contains(&detail_key);
            let mut column = div().flex().flex_col().gap(px(4.0 * p.scale)).child(
                div()
                    .id("notice-collapsed-detail")
                    .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                    .text_size(px(12.0 * p.scale))
                    .line_height(px(17.0 * p.scale))
                    .text_color(p.card_muted)
                    .child(super::approval_text::render_spans(
                        detail_display,
                        &detail_text,
                        detail_open,
                        p,
                    )),
            );
            if super::approval_text::has_short(detail_display) {
                let toggle_key = detail_key.clone();
                column = column.child(
                    super::approval_text::expand_toggle(
                        "notice-collapsed-detail-toggle",
                        detail_open,
                        super::approval_text::omitted_chars(detail_display),
                        "Show full command",
                        "Show less",
                        p,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.expanded.remove(&toggle_key) {
                            this.expanded.insert(toggle_key.clone());
                        }
                        cx.notify();
                    })),
                );
            }
            body.push(column.into_any_element());
        }
        // The terminal's own words (`details`) and what a failed start printed (`errorLines`), behind Details.
        if !collapsed {
            body.extend(self.details_toggle(
                &key,
                vec![text(notice, "details"), text(notice, "errorLines")],
                p,
                cx,
            ));
        }
        if answerable {
            let mut rows = div()
                .id("notice-choices")
                .flex()
                .gap(px(6.0 * p.scale))
                .max_h(px(
                    f32::from(window.viewport_size().height) * if panel { 0.3 } else { 0.45 }
                ))
                .overflow_y_scroll();
            if !collapsed {
                rows = rows.flex_col();
            }
            // CDXC:SessionChat 2026-10-28 DECISION: a folded card shows the rows the chat core names in `collapsedChoices` (the Cmd+Enter row and the No, Q706), so a permission prompt folds to Yes and No; each row keeps its own answer.
            // SEE-ALSO: packages/gx-chat-core/src/questions/notice_choices.rs (collapsed_choice_positions).
            let shown: Vec<&serde_json::Value> = if collapsed {
                notice["collapsedChoices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|position| choices.get(position.as_u64()? as usize))
                    .collect()
            } else {
                choices.iter().collect()
            };
            // CDXC:SessionChat 2026-10-27 DECISION: the number badge is a row's only hint (Q680, "numbers only"): no ⌘Enter or Esc keycap on any row. Both keys keep answering their rows (keyboard.rs).
            // SEE-ALSO: packages/gx-chat-core/src/questions/terminal_prompts.rs (CDXC:SessionChat 2026-10-27).
            let shortcuts: Vec<Option<String>> = vec![None; shown.len()];
            /*
            CDXC:SessionChat 2026-09-27 DECISION:
            User: when a notice card's choices do not fit side by side, "make buttons appear full width and on top of each other", for every card like the model switch confirmation.
            Each collapsed button starts at the width the widest label needs on one line and the row wraps, so the buttons share the row in equal halves only when every label fits whole, and otherwise stack full width; only a label wider than the whole card is still cut with an ellipsis.
            SEE-ALSO: apps/mobile/app/src/chat/native/cards/NoticeCard.tsx
            */
            let basis = collapsed.then(|| {
                shown
                    .iter()
                    .zip(&shortcuts)
                    .map(|(choice, shortcut)| {
                        Self::choice_row_width(
                            &text(choice, "collapsedLabel"),
                            shortcut.as_deref(),
                            p,
                            window,
                        )
                    })
                    .fold(0.0_f32, f32::max)
            });
            if collapsed {
                rows = rows.flex_wrap();
            }
            let more_key = format!("{key}:more");
            let more_open = self.expanded.contains(&more_key);
            let number_hidden = !self.number_keys_answer(window, cx);
            for (choice, shortcut) in shown.iter().copied().zip(shortcuts.clone()) {
                if numbered {
                    if choice["folded"] == true && !more_open {
                        continue;
                    }
                    rows = rows.child(self.dialog_choice(
                        format!("notice-choice:{}", choice["index"]),
                        choice,
                        shortcut,
                        held,
                        rate_limit,
                        number_hidden,
                        Some(json!({"type":"answer","answer":choice["answer"]})),
                        None,
                        p,
                        cx,
                    ));
                    continue;
                }
                // CDXC:SessionChat 2026-09-26 DECISION:
                // User: a notice card's choice must never wrap onto 2 lines; truncate it with "..." and show the whole label on hover.
                // SEE-ALSO: apps/mobile/app/src/chat/native/cards/NoticeCard.tsx, where a choice wraps instead: the user's pick for the phone of 2026-12-27.
                let row = self.choice_row(
                    format!("notice-choice:{}", choice["index"]),
                    text(choice, if collapsed { "collapsedLabel" } else { "label" }),
                    String::new(),
                    false,
                    shortcut,
                    collapsed,
                    true,
                    held,
                    json!({"type":"answer","answer":choice["answer"]}),
                    p,
                    cx,
                );
                rows = rows.child(
                    div()
                        .min_w_0()
                        .when_some(basis, |row, basis| row.flex_grow(1.0).flex_basis(px(basis)))
                        .child(row),
                );
            }
            if numbered && notice["more"].is_object() && !more_open {
                let toggle_key = more_key.clone();
                rows = rows.child(self.dialog_choice(
                    "notice-choice:more".to_string(),
                    &json!({"title": notice["more"]["label"], "detail": notice["more"]["detail"]}),
                    None,
                    false,
                    rate_limit,
                    number_hidden,
                    None,
                    Some(Box::new(move |this: &mut Self, cx: &mut Context<Self>| {
                        this.expanded.insert(toggle_key.clone());
                        cx.notify();
                    })),
                    p,
                    cx,
                ));
            }
            body.push(rows.into_any_element());
        }
        // The sign-in page of a chat whose agent is signing in on this computer, and the box for
        // the code that page ends on (gx-chat-core questions/sign_in.rs).
        // Only a web page opens from here.
        // Broadcast mode draws the link masked and opens and copies its real twin.
        let sign_in_link = text(notice, "signInLink");
        let real_sign_in_link = crate::app::screenshot_mode::real_piece(
            &sign_in_link,
            notice["realSignInLink"].as_str(),
        );
        if notice["signInAutoOpen"] == true {
            self.open_sign_in_page_once(&real_sign_in_link, window, cx);
        }
        if !collapsed && real_sign_in_link.starts_with("https://") {
            body.push(self.sign_in_link_row(sign_in_link, real_sign_in_link, p, cx));
        }
        if !collapsed && notice["signInCode"].is_object() {
            body.push(self.sign_in_code_row(&notice["signInCode"], p, window, cx));
        }
        // CDXC:AgentProviders 2026-11-14 DECISION in server/src/carry_on_compaction.rs (GitHub #608,
        // Q3238): a card Ghostex makes itself can carry checkboxes (Compact first; one per thread
        // on the stopped-threads card, Q68) with an (i) whose quick tooltip says why; a click sends
        // its `answer`, and gxserver redraws the card. The chat core gives them as `checkboxes`
        // (gx-chat-core questions/notice_checkboxes.rs).
        if let Some(rows) = notice["checkboxes"].as_array().filter(|_| !collapsed) {
            let rows: Vec<AnyElement> = rows
                .iter()
                .filter(|row| row.is_object())
                .enumerate()
                .map(|(index, row)| self.notice_checkbox(index, row, p, cx))
                .collect();
            if !rows.is_empty() {
                body.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0 * p.scale))
                        .children(rows)
                        .into_any_element(),
                );
            }
        }
        if !collapsed && !rate_limit && !panel && notice["dialog"].is_object() {
            let (dialog_body, dialog_actions) =
                self.render_terminal_dialog(&notice["dialog"], p, window, cx);
            body.extend(dialog_body);
            footer_end.extend(dialog_actions);
        }
        if !collapsed && !text(notice, "screenTail").is_empty() {
            // CDXC:SessionChat 2026-09-13 DECISION: User: always hide the terminal-output disclosure in narrow chats. Use the shared narrow-chat breakpoint and hide already-expanded output as well.
            if f32::from(self.bounds.get().size.width) / p.scale <= 1070.0 {
                body.push(div().into_any_element());
            } else {
                let tail_key = format!("{key}:tail");
                let tail_open = self.expanded.contains(&tail_key);
                let tail_motion = self.disclosure_frame(&tail_key, tail_open, cx);
                let tail_body_key = tail_key.clone();
                let mut tail = div().flex().flex_col().gap(px(8.0 * p.scale)).child(
                    div()
                        .id("notice-terminal-output")
                        .tab_index(0)
                        .role(gpui::Role::Button)
                        .aria_label(if tail_open {
                            "Hide terminal output"
                        } else {
                            "Show terminal output"
                        })
                        // A quiet text toggle, and the output on the card's own row surface (Q682): the black slab on the chat background read as a hole in the card.
                        .flex()
                        .items_center()
                        .self_start()
                        .gap(px(4.0 * p.scale))
                        .chat_cursor_pointer()
                        .h(px(22.0 * p.scale))
                        .text_size(px(13.0 * p.scale))
                        .text_color(p.muted)
                        .hover(|style| style.text_color(p.foreground))
                        .child(if tail_open {
                            "Hide terminal output"
                        } else {
                            "Show terminal output"
                        })
                        .child(
                            super::disclosure_motion::turned_chevron(
                                self.fold_turn(&tail_key, tail_open, cx),
                                true,
                            )
                            .size(px(12.0 * p.scale))
                            .text_color(p.muted),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.expanded.remove(&tail_key) {
                                this.expanded.insert(tail_key.clone());
                            }
                            cx.notify();
                        })),
                );
                if tail_open || tail_motion.is_some() {
                    tail = tail.child(
                        self.disclosure_body_motion(
                            &tail_body_key,
                            tail_motion,
                            8.0 * p.scale,
                            div()
                                .id("notice-terminal-output-text")
                                .max_h(px(240.0 * p.scale))
                                .overflow_y_scroll()
                                .rounded(px(8.0 * p.scale))
                                .border_1()
                                .border_color(p.control_border)
                                .bg(p.card_row)
                                .p(px(12.0 * p.scale))
                                .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                                .text_size(px(12.0 * p.scale))
                                .line_height(px(17.0 * p.scale))
                                .text_color(p.card_muted)
                                .child(text(notice, "screenTail"))
                                .into_any_element(),
                        ),
                    );
                }
                body.push(tail.into_any_element());
            }
        }
        // One dropdown in place of every button on the account cards (`actionMenu`, gx-chat-core
        // questions/account_wait.rs `wait_action_menu`).
        let action_menu = !collapsed
            && notice["actionMenu"]["items"]
                .as_array()
                .is_some_and(|items| !items.is_empty());
        if action_menu {
            actions.push(self.notice_action_menu(notice, &snapshot, held, p, cx));
        } else {
            // CDXC:AgentProviders 2026-11-13 DECISION: User picked the main button (Q2978 A): an action
            // the chat core marks `primary` ("Continue with Opus 5.5 on ST", questions/account_wait.rs)
            // leads the footer filled, and Switch account sits beside it as a secondary button.
            let lead = (!collapsed)
                .then(|| {
                    notice["actions"]
                        .as_array()
                        .and_then(|list| list.iter().find(|action| action["primary"] == true))
                        .cloned()
                })
                .flatten();
            if let Some(action) = lead.as_ref() {
                if action["kind"] == "openModelPicker" {
                    actions.push(
                        self.tone_button(
                            gpui::SharedString::from(format!(
                                "notice-action:{}",
                                text(action, "id")
                            )),
                            &text(action, "label"),
                            Some("titlebar/switch-horizontal.svg"),
                            ToneButton::Primary,
                            None,
                            held,
                            p,
                        )
                        .when(!held, |button| {
                            button.on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_model_menu(None, window, cx)
                            }))
                        })
                        .into_any_element(),
                    );
                } else {
                    let answer = json!({"type":"answer","answer":action["answer"].clone()});
                    actions.push(
                        self.tone_button(
                            gpui::SharedString::from(format!(
                                "notice-action:{}",
                                text(action, "id")
                            )),
                            &text(action, "label"),
                            None,
                            ToneButton::Primary,
                            None,
                            held,
                            p,
                        )
                        .when(!held, |button| {
                            button.on_click(
                                cx.listener(move |this, _, _, cx| this.invoke(answer.clone(), cx)),
                            )
                        })
                        .into_any_element(),
                    );
                }
            }
            // CDXC:AgentProviders 2026-09-13 DECISION: User approved restricting Switch account to relevant notices after it appeared on a queued reply. Only sign-in and usage-limit notices offer the existing account picker beside Open terminal, superseding the September 12 rule for all terminal notices.
            if !collapsed
                && snapshot["accountPanel"].is_object()
                && matches!(notice["kind"].as_str(), Some("loginExpired" | "usageLimit"))
            {
                actions.push(
                    self.tone_button(
                        "notice-switch-account",
                        "Switch account",
                        Some("titlebar/switch-horizontal.svg"),
                        if lead.is_some() {
                            ToneButton::Secondary
                        } else {
                            ToneButton::Primary
                        },
                        None,
                        false,
                        p,
                    )
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                        this.show_account_panel(event.position(), window, cx)
                    }))
                    .into_any_element(),
                );
            }
            // Trust and Remember stays reachable on a collapsed picker, as on
            // the React card: the collapsed rows are the prompt's own Yes/No.
            for action in notice["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|action| !collapsed || action["kind"] == "trustAndRemember")
                .filter(|action| action["primary"] != true)
            {
                if action["kind"] == "switchToTerminal" {
                    actions.push(
                        self.tone_button(
                            "notice-terminal-view",
                            "Terminal view",
                            Some("titlebar/terminal-2.svg"),
                            ToneButton::Secondary,
                            None,
                            false,
                            p,
                        )
                        .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                            // Only a Terminal-based chat's card has this button (gx-chat-core
                            // extras/native_switch.rs `strip_switch_to_terminal`).
                            this.perform_composer_action(
                                "terminalView",
                                event.position(),
                                window,
                                cx,
                            )
                        }))
                        .into_any_element(),
                    );
                } else if action["kind"] == "openModelPicker" {
                    actions.push(
                        self.tone_button(
                            gpui::SharedString::from(format!(
                                "notice-action:{}",
                                text(action, "id")
                            )),
                            &text(action, "label"),
                            Some("titlebar/switch-horizontal.svg"),
                            ToneButton::Secondary,
                            None,
                            held,
                            p,
                        )
                        .when(!held, |button| {
                            button.on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_model_menu(None, window, cx)
                            }))
                        })
                        .into_any_element(),
                    );
                } else {
                    // The first action the chat can answer itself is the card's one filled button
                    // when no account switch already took that place.
                    let kind = if actions.is_empty() {
                        ToneButton::Primary
                    } else {
                        ToneButton::Secondary
                    };
                    let answer = json!({"type":"answer","answer":action["answer"].clone()});
                    // A button that opens a page in the browser ("Verify account" on Antigravity's
                    // verify card, server/src/session_chat_antigravity_turn_error.rs).
                    if action["kind"] == "openLink" {
                        let href = text(action, "url");
                        actions.push(
                            self.tone_button(
                                gpui::SharedString::from(format!(
                                    "notice-action:{}",
                                    text(action, "id")
                                )),
                                &text(action, "label"),
                                Some("titlebar/external-link.svg"),
                                kind,
                                None,
                                false,
                                p,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.invoke(
                                    json!({"type":"openMarkdownLink","href":href.clone(),"external":true}),
                                    cx,
                                )
                            }))
                            .into_any_element(),
                        );
                        continue;
                    }
                    // The every-account-full card's "Sign in …" (gx-chat-core
                    // questions/account_wait.rs): Settings > Accounts on that account's sign-in, as
                    // the Accounts & limits panel's Reconnect does.
                    if action["kind"] == "accountSignIn" {
                        let command = json!({
                            "type": "openAccountsSettings",
                            "reconnectAccountId": action["accountId"].clone(),
                        });
                        actions.push(
                            self.tone_button(
                                gpui::SharedString::from(format!(
                                    "notice-action:{}",
                                    text(action, "id")
                                )),
                                &text(action, "label"),
                                None,
                                kind,
                                None,
                                false,
                                p,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.handle_action(
                                    &super::actions::NativeChatAction {
                                        command: command.clone(),
                                    },
                                    window,
                                    cx,
                                )
                            }))
                            .into_any_element(),
                        );
                        continue;
                    }
                    let starts_sign_in =
                        action["id"] == "agentSignIn" || action["id"] == "agentSignInOtherWay";
                    // CDXC:AgentProviders 2026-12-10 DECISION: User: "clicking on sign in here does nothing" on a Linux session's "<account> is signed out" card viewed from a Mac. The card's Sign in again runs the login on the session's computer, whose browser nobody at this device sees, so a session on another computer opens Settings › Accounts on that computer with the account's sign-in started instead: its page opens here and the code is pasted here (fromAnotherDevice, server/src/accounts/setup.rs), as the phone's card does.
                    let remote_sign_in = (action["id"] == "reconnectAccount"
                        && self.config.machine_id != ghostex_gx_core::LOCAL_MACHINE_ID)
                        .then(|| text(action, "accountId"))
                        .filter(|account| !account.is_empty());
                    let action_label = text(action, "label");
                    let action_label = if action["id"] == "useOwnLogin" {
                        ghostex_i18n::tr(&action_label)
                    } else {
                        action_label.as_str()
                    };
                    actions.push(
                        self.tone_button(
                            gpui::SharedString::from(format!(
                                "notice-action:{}",
                                text(action, "id")
                            )),
                            action_label,
                            None,
                            kind,
                            None,
                            held,
                            p,
                        )
                        .when(!held, |button| {
                            button.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(account) = remote_sign_in.as_deref() {
                                    this.open_accounts_settings(Some(account), true, cx);
                                    return;
                                }
                                if starts_sign_in {
                                    this.sign_in_code.pressed_at = Some(web_time::Instant::now());
                                }
                                this.invoke(answer.clone(), cx)
                            }))
                        })
                        .into_any_element(),
                    );
                }
            }
            if !collapsed && notice["otherAgents"].is_object() {
                actions.push(self.notice_other_agents(&notice["otherAgents"], held, p, cx));
            }
            if notice_offers_dismiss(notice, &snapshot) {
                footer_end.push(
                    self.tone_button(
                        "dismiss-notice",
                        "Dismiss",
                        None,
                        ToneButton::Secondary,
                        None,
                        false,
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.invoke(json!({"type":"dismissNotice"}), cx)
                    }))
                    .into_any_element(),
                );
            }
        }
        if let Some(error) = snapshot["noticeError"].as_str() {
            body.push(
                div()
                    .id("notice-choice-error")
                    .role(gpui::Role::Alert)
                    .text_size(px(14.0 * p.scale))
                    .line_height(px(19.25 * p.scale))
                    .text_color(p.card_muted)
                    .child(error.to_owned())
                    .into_any_element(),
            );
        }
        // The chevron turns with the notice's fold (disclosure_motion.rs `turned_chevron`).
        let header_turn = self.fold_turn(&key, !collapsed, cx);
        let press: Option<Box<dyn FnOnce(gpui::Div) -> gpui::Stateful<gpui::Div>>> =
            foldable.then(|| {
                let toggle = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    if !this.expanded.remove(&key) {
                        this.expanded.insert(key.clone());
                    }
                    cx.notify();
                });
                Box::new(move |row: gpui::Div| {
                    row.id("notice-header")
                        .tab_index(0)
                        .role(gpui::Role::Button)
                        .aria_label(if collapsed {
                            "Show all options"
                        } else {
                            "Show less"
                        })
                        .chat_cursor_pointer()
                        .on_click(toggle)
                }) as Box<dyn FnOnce(gpui::Div) -> gpui::Stateful<gpui::Div>>
            });
        let trailing = if foldable {
            vec![
                super::disclosure_motion::turned_chevron(header_turn, true)
                    .size(px(14.0 * p.scale))
                    .text_color(p.muted)
                    .flex_shrink_0()
                    .into_any_element(),
            ]
        } else {
            Vec::new()
        };
        // The spans belong to the title that is drawn: a panel's own title is not the notice's.
        let panel_title = Some(text(&notice["dialog"]["presentation"], "title"))
            .filter(|title| panel && !title.is_empty());
        let title_display = if approval {
            Some(&notice["approval"]["titleDisplay"])
        } else if panel_title.is_none() {
            Some(sent_words(notice, "title", "titleDisplay").1)
        } else {
            None
        };
        let detail_display = approval.then_some(&notice["approval"]["sourceDisplay"]);
        Some(self.tone_card_with_displays(
            ToneCardParts {
                look: tone_look(&text(notice, "tone"), p),
                title: if approval {
                    text(&notice["approval"], "title")
                } else {
                    panel_title.unwrap_or_else(|| sent_words(notice, "title", "titleDisplay").0)
                },
                detail: text(&notice["approval"], "source"),
                trailing,
                body: super::tone_card::dim_pending(body, pending),
                footer_start: if pending {
                    vec![super::tone_card::pending_answer_note(
                        "notice-answer-pending",
                        &text(&snapshot["approvalPending"], "sending"),
                        p,
                    )]
                } else if let Some(note) = notice["signInNote"].as_str() {
                    // "Waiting for the browser…" while the agent's sign-in runs.
                    vec![super::tone_card::pending_answer_note(
                        "notice-sign-in-wait",
                        note,
                        p,
                    )]
                } else {
                    Vec::new()
                },
                footer_note: None,
                // The notice's own actions sit at the footer's right end, ahead of its dialog
                // buttons and Dismiss.
                footer_end: actions.into_iter().chain(footer_end).collect(),
            },
            title_display,
            detail_display,
            Some(ToneBodyMotion {
                key: &body_key,
                frame: motion,
                shut: collapsed,
            }),
            press,
            None,
            p,
        ))
    }
}

impl NativeChatView {
    /// The account cards' one dropdown (`actionMenu`): a neutral button with its label and a
    /// chevron that opens the chat's menu, one row per choice, each whole.
    ///
    /// CDXC:AgentProviders 2026-11-27 DECISION:
    /// User, on the account-switch page: "I want the options there shown as one dropdown under
    /// choices, not as individual buttons, if you get my point, so we can fit this even if the
    /// screen is narrower." The card's Sign in, Pick an account, Use, Wait and Stop buttons became
    /// rows of one menu; Pick an account opens the account panel as its submenu.
    /// SEE-ALSO: packages/gx-chat-core/src/questions/account_wait.rs (the items),
    /// apps/mobile/app/src/chat/native/cards/NoticeCard.tsx (the phone's menu).
    fn notice_action_menu(
        &self,
        notice: &Value,
        snapshot: &Value,
        held: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = notice_action_menu_rows(notice, snapshot);
        let label = Some(text(&notice["actionMenu"], "label"))
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| {
                ghostex_gx_chat_core::questions::account_wait::ACTION_MENU_LABEL.to_string()
            });
        let locked = held || rows.is_empty();
        self.tone_button(
            "notice-action-menu",
            &label,
            None,
            ToneButton::Secondary,
            None,
            locked,
            p,
        )
        .aria_label(format!(
            "{label}, {}",
            ghostex_gx_protocol::plural(rows.len(), "choice", "choices")
        ))
        .child(
            svg()
                .path("titlebar/chevron-down.svg")
                .size(px(14.0 * p.scale))
                .flex_shrink_0()
                .text_color(p.foreground),
        )
        .when(!locked, |button| {
            button.on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.show_chat_menu_at(
                        rows.clone(),
                        event.position(),
                        NOTICE_ACTION_MENU_WIDTH,
                        window,
                        cx,
                    );
                }),
            )
        })
        .into_any_element()
    }

    /// Use another agent on the card of an agent that did not start (`otherAgents`, gx-chat-core
    /// questions/other_agent.rs): the menu of the agents this chat can go on with.
    fn notice_other_agents(
        &self,
        other: &Value,
        held: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows: Vec<Value> = other["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                let mut row = json!({
                    "label": text(item, "label"),
                    "command": item["command"].clone(),
                });
                if let Some(icon) = item["icon"].as_str().filter(|icon| !icon.is_empty()) {
                    row["icon"] = json!(icon);
                }
                row
            })
            .collect();
        self.tone_button(
            NOTICE_OTHER_AGENTS_TRIGGER,
            ghostex_i18n::tr(&text(other, "label")),
            None,
            ToneButton::Secondary,
            None,
            held,
            p,
        )
        .when(!held, |button| {
            button.on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if this.chat_menu_toggled_shut(NOTICE_OTHER_AGENTS_TRIGGER, cx) {
                        return;
                    }
                    this.show_chat_menu_at(rows.clone(), event.position(), 240.0, window, cx);
                }),
            )
        })
        .into_any_element()
    }

    /// A notice's checkbox row: the box, its label, and an (i) with the `hint` tooltip.
    fn notice_checkbox(
        &mut self,
        index: usize,
        checkbox: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let checked = checkbox["checked"] == true;
        let label = text(checkbox, "label");
        let hint = text(checkbox, "hint");
        let answer = json!({"type":"answer","answer":checkbox["answer"].clone()});
        let mut row = div()
            .id(gpui::SharedString::from(format!(
                "notice-checkbox:{}",
                text(checkbox, "id")
            )))
            .role(gpui::Role::CheckBox)
            .aria_label(label.clone())
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .cursor_pointer()
            .child(
                div()
                    .size(px(16.0 * s))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0 * s))
                    .border(px(1.5 * s))
                    // CDXC:SessionChat 2026-11-16 DECISION: User: the Compact first box "is a plain white filled square, so you can't tell whether it is on or off". The tick was drawn in `card_row`, which under window glass is a 6% white wash, so it vanished on the white fill; and the empty box's 6% white `control_border` barely showed. Off is now an empty box with a soft grey outline (the ask card's), on a light fill with the tick in the opaque chat background, never a see-through tone.
                    // SEE-ALSO: apps/mobile/app/src/chat/native/cards/NoticeCard.tsx (the phone's box).
                    .border_color(if checked {
                        p.foreground
                    } else {
                        p.muted.opacity(0.7)
                    })
                    .when(checked, |check| {
                        check.bg(p.foreground).child(
                            svg()
                                .path("titlebar/check.svg")
                                .size(px(12.0 * s))
                                .text_color(p.background),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(14.0 * s))
                    .line_height(px(19.25 * s))
                    .text_color(p.foreground)
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.invoke(answer.clone(), cx)));
        if !hint.is_empty() {
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "notice-checkbox-info:{index}"
                    )))
                    .role(gpui::Role::Button)
                    .aria_label(hint.clone())
                    .size(px(18.0 * s))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path("titlebar/info-circle.svg")
                            .size(px(15.0 * s))
                            .text_color(p.muted),
                    )
                    .managed_tooltip_staying_on_press(
                        gpui_component::Placement::Top.into(),
                        None,
                        Some(super::ask_card::QUICK_TOOLTIP_DELAY),
                        move |window, cx| {
                            crate::app::screenshot_mode::tooltip(hint.clone()).build(window, cx)
                        },
                    ),
            );
        }
        row.into_any_element()
    }
}

/// Whether the notice card ends with Dismiss. A card with rows or a dialog is answered, not
/// closed, until an answer on it is refused or it is an unacknowledged every-account-full
/// usage-limit wait (Q4472; `dismiss_notice` in the chat core's questions/actions.rs).
///
/// CDXC:SessionChat 2026-11-26 WHY: OMP's tool approval the chat leaves to the terminal ("OMP is
/// waiting for tool approval") shows only Terminal view (the owner's decision above
/// `passthrough_presentation` in the chat core's questions/terminal_picker.rs). It has neither rows
/// nor a dialog, so it got the generic Dismiss too, which hid its terminal guidance while OMP still
/// waited for the answer.
fn notice_offers_dismiss(notice: &Value, snapshot: &Value) -> bool {
    // A card whose own Not now closes it (gxserver's `ownsDismiss`) gets no second close button.
    if notice["ownsDismiss"] == true && !snapshot["noticeError"].is_string() {
        return false;
    }
    if ghostex_gx_chat_core::questions::model::is_omp_tool_approval(
        &text(notice, "kind"),
        &text(notice, "title"),
    ) {
        return false;
    }
    let unacknowledged_pool_wait = notice["kind"].as_str() == Some("usageLimit")
        && notice["accountWait"].as_object().is_some_and(|wait| {
            wait.get("provider").and_then(Value::as_str).is_some()
                && wait.get("mode").and_then(Value::as_str).is_none()
                && wait.get("acknowledgedAt").and_then(Value::as_str).is_none()
        });
    (notice["choices"].is_null() && notice["dialog"].is_null())
        || snapshot["noticeError"].is_string()
        || unacknowledged_pool_wait
}

const NOTICE_OTHER_AGENTS_TRIGGER: &str = "notice-other-agents";

/// The widest the account cards' dropdown grows, so a long "Continue with ..." row stays whole.
const NOTICE_ACTION_MENU_WIDTH: f32 = 420.0;

/// The chat menu's rows for a card's `actionMenu`: Settings > Accounts for a sign-in, the account
/// panel as Pick an account's submenu, the card's Dismiss, and every other item's own answer.
/// The rows of a menu of choices the chat core worded (`actionMenu`): a card's dropdown, or the
/// usage mark's menu (work_cards/usage_mark.rs).
pub(super) fn notice_action_menu_rows(notice: &Value, snapshot: &Value) -> Vec<Value> {
    notice["actionMenu"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let label = text(item, "label");
            match item["kind"].as_str().unwrap_or_default() {
                "accountSignIn" => Some(json!({
                    "label": label,
                    "command": {
                        "type": "openAccountsSettings",
                        "reconnectAccountId": item["accountId"].clone(),
                    },
                })),
                "openAccountsSettings" => Some(json!({
                    "label": label,
                    "command": { "type": "openAccountsSettings" },
                })),
                "pickAccount" => snapshot["accountPanel"].is_object().then(|| {
                    json!({
                        "label": label,
                        "children": [{ "accounts": snapshot["accountPanel"].clone() }],
                    })
                }),
                "dismiss" => Some(json!({
                    "label": label,
                    "command": { "type": "dismissNotice" },
                })),
                _ => item["answer"].is_object().then(|| {
                    let mut row = json!({
                        "label": label,
                        "command": { "type": "answer", "answer": item["answer"].clone() },
                    });
                    // What a choice that can't be taken back does, and its question in the row.
                    for key in ["description", "confirm", "confirmLabel"] {
                        if !item[key].is_null() {
                            row[key] = item[key].clone();
                        }
                    }
                    row
                }),
            }
        })
        .collect()
}

impl NativeChatView {
    /// The sign-in page's link with Open and Copy, under a waiting sign-in card.
    fn sign_in_link_row(
        &self,
        url: String,
        real_url: String,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open_url = real_url.clone();
        let copy_url = real_url;
        div()
            .id("notice-sign-in-link")
            .flex()
            .items_center()
            .gap(px(8.0 * p.scale))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                    .text_size(px(12.0 * p.scale))
                    .line_height(px(17.0 * p.scale))
                    .text_color(p.card_muted)
                    .child(url),
            )
            .child(
                self.tone_button(
                    "notice-sign-in-open",
                    "Open",
                    Some("titlebar/external-link.svg"),
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.invoke(
                        json!({"type":"openMarkdownLink","href":open_url.clone(),"external":true}),
                        cx,
                    )
                })),
            )
            .child(
                self.tone_button(
                    "notice-sign-in-copy",
                    "Copy",
                    Some("titlebar/copy.svg"),
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    crate::app::helpers::gpui_copy_to_clipboard(
                        gpui::ClipboardItem::new_string(copy_url.clone()),
                        cx,
                    );
                })),
            )
            .into_any_element()
    }
}

/// How long after Sign in this view still opens the page it brings: `agy acp --login` prints it
/// within a few seconds.
const SIGN_IN_OPEN_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);

/// The longest paste the box takes. A pasted page address can be longer than the code gxserver
/// takes out of it (`agent_sign_in::CODE_LIMIT`), and gxserver says when a code is too long.
const SIGN_IN_CODE_LIMIT: usize = 8192;

/// The sign-in card's code box: its field, for the sign-in it was made for, and when this view's
/// Sign in started a sign-in, so the page it brings opens once.
#[derive(Default)]
pub(super) struct SignInCodeBox {
    pub(super) field: Option<(
        String,
        gpui::Entity<gpui_component::input::InputState>,
        gpui::Subscription,
    )>,
    pub(super) pressed_at: Option<web_time::Instant>,
    opened_page: Option<String>,
}

impl NativeChatView {
    /// Sign in on this card started the sign-in: open the page it brings once, since `agy acp
    /// --login`, Codex's code sign-in and a sign-in for another computer open no browser here
    /// (Q1437, gx-chat-core questions/sign_in.rs). Only a web page opens.
    fn open_sign_in_page_once(&mut self, page: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !page.starts_with("https://")
            || self.sign_in_code.opened_page.as_deref() == Some(page)
            || !self
                .sign_in_code
                .pressed_at
                .is_some_and(|at| at.elapsed() < SIGN_IN_OPEN_WINDOW)
        {
            return;
        }
        self.sign_in_code.opened_page = Some(page.to_string());
        self.sign_in_code.pressed_at = None;
        let href = page.to_string();
        cx.defer_in(window, move |this, _, cx| {
            this.invoke(
                json!({"type":"openMarkdownLink","href":href,"external":true}),
                cx,
            )
        });
    }

    /// The code box under a waiting sign-in card, with Finish sign-in and the refusal of the last
    /// code under it.
    ///
    /// CDXC:AgentProviders 2026-12-01 DECISION in packages/gx-chat-core/src/questions/sign_in.rs
    /// (Q215): the code stays in this field until Finish sign-in sends it once in the `signInCode`
    /// action; the field keeps no draft or history, is emptied after it sends and is dropped with
    /// the card.
    fn sign_in_code_row(
        &mut self,
        code: &Value,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use gpui::AppContext as _;
        use gpui_component::input::{Input, InputEvent, InputState};
        let page = text(code, "page");
        let sign_in_id = text(code, "signInId");
        let sending = code["sending"] == true;
        if self
            .sign_in_code
            .field
            .as_ref()
            .is_none_or(|(for_sign_in, _, _)| *for_sign_in != sign_in_id)
        {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .validate(|value, _| value.len() <= SIGN_IN_CODE_LIMIT && !value.contains('\n'))
                    .placeholder(text(code, "placeholder"))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.send_sign_in_code(window, cx)
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
            self.sign_in_code.field = Some((sign_in_id, input, subscription));
        }
        if code["autoOpen"] == true {
            self.open_sign_in_page_once(&page, window, cx);
        }
        let input = self.sign_in_code.field.as_ref().unwrap().1.clone();
        let empty = input.read(cx).value().trim().is_empty();
        let error = text(code, "error");
        div()
            .flex()
            .flex_col()
            .gap(px(6.0 * p.scale))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0 * p.scale))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&input)
                                .disabled(sending)
                                .caret_color(p.foreground)
                                .w_full()
                                .text_size(px(14.0 * p.scale)),
                        ),
                    )
                    .child(
                        self.tone_button(
                            "notice-sign-in-code-send",
                            &text(code, "button"),
                            None,
                            ToneButton::Primary,
                            None,
                            sending || empty,
                            p,
                        )
                        .when(!sending && !empty, |button| {
                            button.on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.send_sign_in_code(window, cx)
                                }),
                            )
                        }),
                    ),
            )
            .when(!error.is_empty(), |column| {
                column.child(
                    div()
                        .id("notice-sign-in-code-error")
                        .text_size(px(12.0 * p.scale))
                        .line_height(px(17.0 * p.scale))
                        .text_color(p.error())
                        .child(error),
                )
            })
            .into_any_element()
    }

    /// Finish sign-in: the code crosses once in the `signInCode` action and leaves the field.
    fn send_sign_in_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = &self.snapshot["terminalNotice"]["signInCode"];
        if !code.is_object() || code["sending"] == true {
            return;
        }
        let Some((_, input, _)) = self.sign_in_code.field.as_ref() else {
            return;
        };
        let input = input.clone();
        let value = input.read(cx).value().trim().to_string();
        if value.is_empty() {
            return;
        }
        let action = json!({
            "type": "signInCode",
            "agentId": code["agentId"].clone(),
            "signInId": code["signInId"].clone(),
            "code": value,
        });
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.invoke(action, cx);
    }
}
