//! A coordinator's threads' approval cards, relayed to its own chat (`relayedApprovals` in the chat
//! core's snapshot, gx-chat-core extras/relayed_approvals.rs, which holds the DECISION): the card
//! under the thread's "waiting for an answer" report, the Needs you pill's menu, the buttons on the
//! board's Needs you row, and, in the thread's own chat, the "Approved from <coordinator>" line.
//!
//! The buttons are neutral fills, never the dark primary fill, because the card sits on the chat's
//! glass (the user's standing rule: no black fills on glass).

use super::tone_card::{ToneButton, ToneCardParts, tone_look};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

/// The Needs you pill's id and its menu's trigger (menu_toggle.rs).
pub(super) const APPROVALS_MENU: &str =
    ghostex_gx_chat_core::extras::relayed_approvals::APPROVALS_PILL;
pub(super) const APPROVALS_TRIGGER: &str = "chat-pill-approvals";
pub(super) const APPROVALS_MENU_WIDTH: f32 = 480.0;
/// The rows the command box shows before it scrolls inside itself (`tone_card::command_box`'s
/// 160px at 20px a row).
const COMMAND_BOX_ROWS: usize = 8;
/// The least room (unscaled) for the cards in which one too tall keeps its header and its buttons in
/// sight and scrolls between them. With less, that would leave a sliver of it, so the cards scroll
/// as they are.
const APPROVALS_PIN_ROOM: f32 = 260.0;

/// What the open Needs you menu measured of itself (unscaled).
#[derive(Default)]
pub(super) struct ApprovalsFit {
    /// The tallest the menu's content may be: the room above the chat box.
    pub(super) room: std::cell::Cell<f32>,
    /// How tall the cards are, 0 until they were laid out.
    cards: std::cell::Cell<f32>,
    /// What scrolls: the one card, or the list of several.
    read_on: super::inbox_catch_up::low_room::ReadOn,
}

impl ApprovalsFit {
    /// The room for the cards, under the menu's header.
    fn list_room(&self) -> f32 {
        self.room.get()
            - super::chat_pills::MENU_HEADER_HEIGHT
            - super::chat_pills::MENU_SECTION_GAP
    }

    /// Whether the cards need all the room there is, so something scrolls.
    fn full(&self) -> bool {
        self.cards.get() > 0.0 && self.cards.get() >= self.list_room() - 1.0
    }

    /// The menu went away: the next one measures its own cards.
    pub(super) fn forget(&self) {
        self.cards.set(0.0);
        self.read_on.to_top();
    }
}

/// A choice's label this long may be cut at its button's end, so the hover text says it whole.
const CUT_LABEL: usize = 32;
/// A waiting thread's line in the Approvals menu.
const NOTICE_ROW_HEIGHT: f32 = 36.0;

impl NativeChatView {
    pub(super) fn relayed_cards(&self) -> &[Value] {
        self.snapshot["relayedApprovals"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
    }

    /// The card drawn under the report row `message_id`, open or ended.
    pub(super) fn relayed_card_for_report(&self, message_id: &str) -> Option<Value> {
        self.relayed_cards()
            .iter()
            .find(|card| card["anchorId"].as_str() == Some(message_id))
            .cloned()
    }

    /// The open card of the thread `session_id`, for its board row and its Needs you row, when it
    /// has buttons: a card with none (one from an older computer) leaves the row its Open. OMP's
    /// approval left to its terminal has one, Open terminal.
    pub(super) fn relayed_card_for_thread(&self, session_id: &str) -> Option<Value> {
        self.relayed_cards()
            .iter()
            .find(|card| {
                card["open"] == true
                    && card["sessionId"].as_str() == Some(session_id)
                    && card["choices"]
                        .as_array()
                        .is_some_and(|choices| !choices.is_empty())
            })
            .cloned()
    }

    /// One relayed card: the thread's question, its command or arguments (four rows, then the rest
    /// behind Show all, scrolling inside its box) and its own buttons; once it ended, one line saying how. `place` keeps the
    /// element ids apart where the same card shows twice (under the report and in the menu).
    pub(super) fn relayed_approval_card(
        &self,
        card: &Value,
        place: &'static str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(card, "key");
        if card["open"] != true {
            return self.relayed_settled_row(card, place, p, cx);
        }
        let thread = text(card, "threadTitle");
        let header = text(card, "header");
        // A usage limit's pick list (gx-chat-core relayed_approvals.rs `pick_list`) says why in
        // its own wrapped line under the title, not cut off at the end of this one.
        let pick_list = card["pickList"] == true;
        let source = text(card, "source");
        let detail = [
            header.as_str(),
            thread.as_str(),
            if pick_list { "" } else { source.as_str() },
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let mut body = Vec::new();
        if pick_list && !source.is_empty() {
            body.push(
                div()
                    .text_size(px(13.0 * s))
                    .line_height(px(18.0 * s))
                    .text_color(p.card_muted)
                    .child(source.clone())
                    .into_any_element(),
            );
        }
        body.extend(self.relayed_card_body(card, place, p, cx));
        let busy = card["busy"] == true;
        let mut pinned_answers = None;
        let footer_end = if pick_list {
            body.push(self.relayed_pick_list(card, place, busy, p, cx));
            vec![self.relayed_pick_continue(card, place, busy, p, cx)]
        } else if card["answerRows"] == true {
            let answers = self.relayed_answers(card, place, p, cx);
            // In a full menu the answers stay in sight under the text that scrolls, while enough
            // of that text shows over them.
            let taken = Self::relayed_answers_height(card, APPROVALS_MENU_WIDTH - 40.0);
            if place == "menu"
                && self.approvals_fit.full()
                && self.approvals_fit.list_room() - taken >= APPROVALS_PIN_ROOM
            {
                pinned_answers = Some(answers);
            } else {
                body.push(answers);
            }
            Vec::new()
        } else {
            self.relayed_buttons(card, place, busy, p, cx)
        };
        // Autopilot's line, as on the thread's own card, takes the card's buttons on its row
        // (`autopilot_card_line`), pinned at the card's bottom as the buttons were.
        let (autopilot, footer_end) = if Self::has_autopilot_line(&card["autopilot"]) {
            (
                self.autopilot_card_line(
                    &format!("relay:{place}:{key}"),
                    &card["autopilot"],
                    footer_end,
                    p,
                    cx,
                ),
                Vec::new(),
            )
        } else {
            (None, footer_end)
        };
        // The answer on its way: the card dims and holds with "Sending…" until gxserver applied
        // it, then reads as answered here (CDXC:SessionChat 2026-11-08 in the chat core's
        // questions/pending_approval.rs).
        let body = super::tone_card::dim_pending(body, busy);
        let open_thread = json!({
            "type": "openCoordinatorThread",
            "projectId": text(card, "projectId"),
            "sessionId": text(card, "sessionId"),
        });
        let note = text(card, "note");
        let mut footer_start = Vec::new();
        footer_start.extend((!note.is_empty()).then(|| {
            div()
                .id(gpui::SharedString::from(format!(
                    "relay-open:{place}:{key}"
                )))
                .role(gpui::Role::Link)
                .text_size(px(12.0 * s))
                .text_color(p.muted)
                .chat_cursor_pointer()
                .hover(|style| style.text_color(p.foreground))
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip("Open the thread").build(window, cx)
                })
                .child(note)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(open_thread.clone(), cx);
                }))
                .into_any_element()
        }));
        if busy {
            footer_start = vec![super::tone_card::pending_answer_note(
                "relay-pending",
                "Sending…",
                p,
            )];
        } else if let Some(stop) =
            self.stop_asking_button(&card["approvalWhy"], &format!("{place}:{key}"), p, cx)
        {
            footer_start.insert(0, stop);
        }
        footer_start.extend(autopilot);
        let trailing = card["dismiss"]
            .is_object()
            .then(|| {
                self.dismiss_card_button(&format!("{place}:{key}"), card["dismiss"].clone(), p, cx)
            })
            .into_iter()
            .collect();
        // As wide as the footer, so the footer's own words wrap under them.
        footer_start.splice(0..0, pinned_answers);
        self.tone_card_with_displays(
            ToneCardParts {
                look: super::tone_card::ToneLook {
                    // A usage limit is no approval: a clock, as its wait is (Q1073 page).
                    icon: if text(card, "kind") == "account" {
                        "titlebar/clock.svg"
                    } else {
                        "titlebar/shield-check.svg"
                    }
                    .to_string(),
                    ..tone_look("approval", p)
                },
                title: text(card, "title"),
                detail,
                trailing,
                body,
                footer_start,
                footer_note: None,
                footer_end,
            },
            Some(&card["titleDisplay"]),
            None,
            None,
            None,
            (place == "menu" && self.menu_cards() == 1).then(|| super::tone_card::ToneReadOn {
                on: self.approvals_fit.read_on.clone(),
                redraw: Box::new(Self::redraws_menu(cx)),
            }),
            p,
        )
    }

    /// What an open card asks about: its path, its command or arguments with Show all, the reason,
    /// when it closes by itself and the last refusal. Catch up draws the same inside its card
    /// (inbox_catch_up/answers.rs).
    pub(super) fn relayed_card_body(
        &self,
        card: &Value,
        place: &'static str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let key = text(card, "key");
        let mut body = Vec::new();
        body.extend(self.plain_step(&card["step"], &format!("{place}:{key}"), p, cx));
        let folds = super::plain_step::folds(&card["step"]);
        let path = text(card, "path");
        if !path.is_empty() && !folds {
            body.push(
                div()
                    .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                    .text_size(px(12.0 * s))
                    .line_height(px(17.0 * s))
                    .text_color(p.card_muted)
                    .child(super::approval_text::render_inline(
                        &card["pathDisplay"],
                        &path,
                        p,
                    ))
                    .into_any_element(),
            );
        }
        let code = text(card, "code");
        if !code.is_empty() && !folds {
            let open_key = format!("relay-code:{key}");
            let expanded = self.expanded.contains(&open_key);
            let code_display = &card["codeDisplay"];
            let preview = text(card, "codePreview");
            let more = text(card, "codeMore");
            let shown = if expanded || preview.is_empty() {
                code.clone()
            } else {
                preview
            };
            let shell = text(card, "codeLabel") == "Command";
            let mut column = div().flex().flex_col().gap(px(4.0 * s)).child(
                super::approval_text::command_box_display(
                    code_display,
                    &shown,
                    shell,
                    expanded,
                    // In a full menu the card scrolls, and never a box inside it too.
                    place == "menu" && self.approvals_fit.full(),
                    p,
                ),
            );
            if !more.is_empty() || super::approval_text::has_short(code_display) {
                let toggle_key = open_key.clone();
                column = column.child(
                    super::approval_text::expand_toggle(
                        gpui::SharedString::from(format!("relay-code-toggle:{place}:{key}")),
                        expanded,
                        super::approval_text::omitted_chars(code_display),
                        "Show all",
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
            // gxserver's own cut of the command ("12 more lines in the terminal"), whatever the
            // card shortened: the end shown above is not the command's end.
            let cut = text(card, "codeCut");
            if !cut.is_empty() {
                column = column.child(div().text_size(px(12.0 * s)).text_color(p.muted).child(cut));
            }
            body.push(column.into_any_element());
        }
        let reason = text(&card["reason"], "text");
        if !reason.is_empty() {
            body.push(
                div()
                    .text_size(px(12.5 * s))
                    .text_color(gpui::rgb(0xf5a524))
                    .child(super::approval_text::render_inline(
                        &card["reasonDisplay"],
                        &reason,
                        p,
                    ))
                    .into_any_element(),
            );
        }
        body.extend(self.approval_why(&card["approvalWhy"], &format!("{place}:{key}"), p, cx));
        if let Some(line) = card["autoBlockAt"]
            .as_str()
            .and_then(|at| super::tone_card::auto_block_line(at, p))
        {
            body.push(line);
        }
        let error = text(card, "error");
        if !error.is_empty() {
            body.push(
                div()
                    .text_size(px(12.5 * s))
                    .text_color(gpui::rgb(0xef9999))
                    .child(error)
                    .into_any_element(),
            );
        }
        body
    }

    /// The row picked on `card`'s pick list: the reader's, else the first.
    fn relayed_pick(&self, card: &Value) -> usize {
        let count = card["choices"].as_array().map_or(0, Vec::len);
        self.relay_picks
            .get(&text(card, "key"))
            .copied()
            .filter(|index| *index < count)
            .unwrap_or(0)
    }

    /// A usage limit's ways out as rows, each with what it does under it; a click picks one and
    /// Continue ([`Self::relayed_pick_continue`]) sends it (CDXC:Coordinators 2026-12-09 in the
    /// chat core's extras/relayed_approvals.rs `pick_list`).
    fn relayed_pick_list(
        &self,
        card: &Value,
        place: &'static str,
        busy: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(card, "key");
        let picked = self.relayed_pick(card);
        let rows = card["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, choice)| {
                let on = index == picked;
                let label = text(choice, "label");
                let hint = text(choice, "hint");
                let dot = div()
                    .flex_none()
                    .mt(px(2.0 * s))
                    .size(px(16.0 * s))
                    .rounded_full()
                    .border_2()
                    .border_color(if on { p.foreground } else { p.muted })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(on, |dot| {
                        dot.child(div().size(px(8.0 * s)).rounded_full().bg(p.foreground))
                    });
                let words = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0 * s))
                    .child(
                        div()
                            .text_size(px(13.5 * s))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if text(choice, "tone") == "deny" {
                                gpui::rgb(0xec5357).into()
                            } else {
                                p.foreground
                            })
                            .child(label.clone()),
                    )
                    .when(!hint.is_empty(), |words| {
                        words.child(
                            div()
                                .text_size(px(12.0 * s))
                                .line_height(px(16.0 * s))
                                .text_color(p.card_muted)
                                .child(hint),
                        )
                    });
                let card_key = key.clone();
                div()
                    .id(gpui::SharedString::from(format!(
                        "relay-pick:{place}:{key}:{index}"
                    )))
                    .role(gpui::Role::RadioButton)
                    .aria_label(gpui::SharedString::from(label))
                    .flex()
                    .items_start()
                    .gap(px(10.0 * s))
                    .px(px(10.0 * s))
                    .py(px(8.0 * s))
                    .rounded(px(8.0 * s))
                    .border_1()
                    .border_color(if on { p.foreground } else { p.border })
                    .when(!busy, |row| {
                        row.chat_cursor_pointer()
                            .hover(|style| style.bg(p.card_row))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.relay_picks.insert(card_key.clone(), index);
                                cx.notify();
                            }))
                    })
                    .child(dot)
                    .child(words)
                    .into_any_element()
            });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0 * s))
            .children(rows)
            .into_any_element()
    }

    /// The pick list's one button: sends the picked row's answer, as its own button would.
    fn relayed_pick_continue(
        &self,
        card: &Value,
        place: &'static str,
        busy: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = text(card, "key");
        let button = self.tone_button(
            gpui::SharedString::from(format!("relay-pick-continue:{place}:{key}")),
            "Continue",
            None,
            ToneButton::Secondary,
            None,
            busy,
            p,
        );
        if busy {
            return button.into_any_element();
        }
        let action =
            json!({"type": "answerRelayedApproval", "key": key, "choice": self.relayed_pick(card)});
        button
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.invoke(action.clone(), cx);
            }))
            .into_any_element()
    }

    /// The card's buttons, in the thread card's order, each with its tooltip.
    fn relayed_buttons(
        &self,
        card: &Value,
        place: &'static str,
        busy: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let key = text(card, "key");
        card["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, choice)| {
                let label = text(choice, "label");
                let tooltip = text(choice, "tooltip");
                let button = self.tone_button(
                    gpui::SharedString::from(format!("relay-choice:{place}:{key}:{index}")),
                    &label,
                    None,
                    ToneButton::Secondary,
                    None,
                    busy,
                    p,
                );
                let button = if text(choice, "tone") == "deny" {
                    button.text_color(gpui::rgb(0xec5357))
                } else {
                    button
                };
                let button = button.when_some(
                    crate::app::window::native_modal_kit::button_tooltip(&label, &tooltip, ""),
                    |button, tip| button.tooltip(tip),
                );
                if busy {
                    return button.into_any_element();
                }
                let action = json!({"type": "answerRelayedApproval", "key": key, "choice": index});
                button
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(action.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The × that puts a thread's card away without answering it (`dismiss_command` in gx-chat-core
    /// extras/relayed_approvals.rs, which holds the user's decision).
    pub(super) fn dismiss_card_button(
        &self,
        id: &str,
        command: Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.tone_icon_button(
            gpui::SharedString::from(format!("dismiss-card:{id}")),
            "titlebar/x.svg",
            "Discard",
            p,
        )
        .tooltip(|window, cx| {
            crate::app::screenshot_mode::tooltip("Discard without answering").build(window, cx)
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.invoke(command.clone(), cx);
        }))
        .into_any_element()
    }

    /// An ended card as the shared one-line card (`SINGLE_LINE_CARD`): the approvals shield in the
    /// tile with how it ended as the badge (a green check, a red cross, an amber clock), how it
    /// ended as the title and when; it opens to the whole question, the sentence and the command it
    /// asked about, so the line needs no hover text (CDXC:Tooltips 2026-12-26 on gpui-component's
    /// `TOOLTIP_MAX_LINES`: the question of a many-tool approval made one the height of the window).
    ///
    /// CDXC:SessionChat 2026-11-15 DECISION: User, picking Q3401 B on the event cards page
    /// (~/.local/share/agent-work/Ghostex/chat-event-cards/more-cards.html): a settled approval is
    /// the shared card that opens, not the smaller tinted line whose sentence wrapped to two lines.
    /// The phone matches (RelayedApprovalCard.tsx `RelayedSettledRow`).
    fn relayed_settled_row(
        &self,
        card: &Value,
        place: &'static str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let shape = &*super::cards::SINGLE_LINE_CARD;
        let key = format!("relay-settled:{place}:{}", text(card, "key"));
        let open = self.is_expanded(&key, false);
        let motion = self.disclosure_frame(&key, open, cx);
        let time = text(card, "settledTime");
        let thread = text(card, "threadTitle");
        // Open, the question stands whole in the body, so the line keeps only its thread.
        let detail = if open {
            thread
        } else {
            text(card, "settledDetail")
        };
        let lead = text(card, "settledLead");
        let title = lead.trim_end_matches('.').to_string();
        let sentence = text(card, "settledText");
        let question = text(card, "title");
        let tile = shape.tile("titlebar/shield-check.svg", p);
        let tile = match text(card, "settledTone").as_str() {
            "good" => tile.child(shape.check_badge(p)),
            "bad" => tile.child(shape.error_badge(p)),
            "warn" => tile.child(shape.badge(
                gpui::rgb(0xd97706).into(),
                "titlebar/chat-card-clock.svg",
                gpui::white(),
                p,
            )),
            _ => tile,
        };
        let toggle_key = key.clone();
        let hover = super::cards::card_hover_fill(p);
        let header = div()
            .id(gpui::SharedString::from(format!("{key}:header")))
            .role(gpui::Role::Button)
            .aria_label(format!("{lead} {detail} {sentence}"))
            .aria_expanded(open)
            .h(px(shape.header_height(s)))
            .px(px(shape.padding_x * s))
            .flex()
            .items_center()
            .gap(px(super::cards::TITLE_ROW_GAP * s))
            .min_w_0()
            .chat_cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_marker_disclosure(toggle_key.clone(), open, row, cx)
                })
            })
            .child(tile)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .child(
                        shape
                            .title(div().min_w_0().truncate(), p)
                            .text_color(p.foreground)
                            .child(title),
                    )
                    .when(!detail.is_empty(), |row| {
                        row.child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(shape.title_size * s))
                                .text_color(p.muted)
                                .child(detail),
                        )
                    }),
            )
            .when(!time.is_empty(), |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME * s))
                        .text_color(p.muted)
                        .child(time),
                )
            })
            // A dismissed card's way back.
            .when(card["restore"].is_object(), |row| {
                let command = card["restore"]["command"].clone();
                let label = text(&card["restore"], "label");
                row.child(
                    div()
                        .id(gpui::SharedString::from(format!("{key}:restore")))
                        .role(gpui::Role::Button)
                        .aria_label(gpui::SharedString::from(label.clone()))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME * s))
                        .text_color(p.muted)
                        .chat_cursor_pointer()
                        .hover(|style| style.text_color(p.foreground))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(command.clone(), cx);
                        })),
                )
            });
        let opened = (open || motion.is_some()).then(|| {
            let code = text(card, "code");
            let body = shape
                .open_body(div(), p)
                .px(px(12.0 * s))
                .pt(px(8.0 * s))
                .pb(px(10.0 * s))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.0 * s))
                .text_size(px(13.0 * s))
                .text_color(p.card_muted)
                .when(!question.is_empty(), |body| {
                    body.child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .text_color(p.foreground)
                            .child(super::approval_text::render_inline(
                                &card["titleDisplay"],
                                &question,
                                p,
                            )),
                    )
                })
                .when(!sentence.is_empty(), |body| body.child(sentence.clone()))
                .when(!code.is_empty(), |body| {
                    body.child(super::approval_text::command_box_display(
                        &card["codeDisplay"],
                        &code,
                        text(card, "codeLabel") == "Command",
                        true,
                        false,
                        p,
                    ))
                })
                .into_any_element();
            self.disclosure_body_motion(&key, motion, 0.0, body)
        });
        shape
            .shell(div(), p)
            .id(gpui::SharedString::from(key.clone()))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .children(opened)
            .into_any_element()
    }

    /// The Approvals menu's height (unscaled): as tall as its cards were laid out, up to the room
    /// above the chat box (option_menu/window.rs). Before they were, each card's estimate.
    ///
    /// CDXC:SessionChat 2026-12-27 DECISION:
    /// User, of a usage limit's card whose choices had one row's height: "this is broken make this floating card have more heigth". The menu took its height from the estimate alone, which did not count the choices, and squeezed the card into it. An estimate falls short again with the next thing a card learns to say, so the cards' own height is what counts; only a card with no room left scrolls.
    pub(super) fn approvals_menu_height(&self) -> Option<f32> {
        let open: Vec<&Value> = self
            .relayed_cards()
            .iter()
            .filter(|card| card["open"] == true)
            .collect();
        if open.is_empty() {
            return None;
        }
        let around = super::chat_pills::MENU_HEADER_HEIGHT + super::chat_pills::MENU_SECTION_GAP;
        let measured = self.approvals_fit.cards.get();
        if measured > 0.0 {
            return Some(around + measured);
        }
        let cards: f32 = open
            .iter()
            .map(|card| match self.notice_of_relayed(card) {
                Some(_) => NOTICE_ROW_HEIGHT + 2.0,
                None => self.approvals_card_height(card) + 8.0,
            })
            .sum();
        Some(around + cards)
    }

    /// One open card's height (unscaled) as the menu estimates it.
    pub(super) fn approvals_card_height(&self, card: &Value) -> f32 {
        let key = text(card, "key");
        let preview = text(card, "codePreview");
        let expanded = self.expanded.contains(&format!("relay-code:{key}"));
        let code = if expanded || preview.is_empty() {
            text(card, "code")
        } else {
            preview
        };
        let rows = code
            .lines()
            .map(ghostex_gx_chat_core::questions::permission_card::wrapped_rows)
            .sum::<usize>()
            .min(COMMAND_BOX_ROWS) as f32;
        let title_lines = (text(card, "title").chars().count() as f32 / 52.0)
            .ceil()
            .max(1.0);
        // Header (title rows and the detail line), footer, the card's padding.
        let mut height = 30.0 + title_lines * 20.0 + 18.0 + 48.0;
        // A usage limit's reason and its pick list (`relayed_pick_list`): a label, its hint, the
        // row's padding and the gap to the next.
        if card["pickList"] == true {
            let source = text(card, "source").chars().count() as f32;
            height += 12.0 + (source / 66.0).ceil() * 18.0;
            height += card["choices"].as_array().map_or(0, Vec::len) as f32 * 62.0;
        }
        if card["answerRows"] == true {
            height += 12.0 + Self::relayed_answers_height(card, APPROVALS_MENU_WIDTH - 40.0);
        }
        if rows > 0.0 {
            height += 12.0
                + 22.0
                + rows * 20.0
                + if text(card, "codeMore").is_empty() {
                    0.0
                } else {
                    22.0
                };
        }
        // The warning and error lines wrap (about 62 characters a row in the menu's width)
        // and the "blocks this at" line is one more row; each sits 12px below the last.
        let wrapped = |line: String| {
            if line.is_empty() {
                0.0
            } else {
                12.0 + (line.chars().count() as f32 / 62.0).ceil().max(1.0) * 21.0
            }
        };
        height += wrapped(text(&card["reason"], "text"));
        height += wrapped(text(card, "error"));
        // Which level asked, or the open notice with its two buttons (approval_why.rs).
        let why = &card["approvalWhy"];
        if why["notice"].is_object() {
            height += wrapped(text(&why["notice"], "text")) + 20.0 + 20.0 + 38.0;
        } else {
            height += wrapped(text(why, "text"));
        }
        // Autopilot's line takes the footer's row with the buttons; long words wrap beside them.
        if !text(&card["autopilot"], "text").is_empty() {
            height += (text(&card["autopilot"], "text").chars().count() as f32 / 40.0)
                .ceil()
                .max(1.0)
                * 21.0
                - 21.0;
        }
        if card["autoBlockAt"]
            .as_str()
            .is_some_and(|at| !at.is_empty())
        {
            height += 12.0 + 21.0;
        }
        height + 4.0
    }

    /// The Inbox notice of an open card (`title`, `open`).
    fn notice_of_relayed(&self, card: &Value) -> Option<Value> {
        self.snapshot["workDock"]["rows"]
            .as_array()?
            .iter()
            .find(|row| row["card"] == card["key"] && row["notice"]["open"].is_object())
            .map(|row| row["notice"].clone())
    }

    /// One waiting thread in the menu: what it asks and its name. A click opens the floating card.
    fn approvals_menu_row(
        &self,
        card: &Value,
        notice: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let title = crate::app::screenshot_mode::masked_string(text(notice, "title"));
        let thread = crate::app::screenshot_mode::masked_string(text(card, "threadTitle"));
        let open = notice["open"].clone();
        div()
            .id(gpui::SharedString::from(format!(
                "relay-menu-row:{}",
                text(card, "key")
            )))
            .role(gpui::Role::Button)
            .aria_label(format!("{title}. {thread}"))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .h(px(NOTICE_ROW_HEIGHT * s))
            .px(px(10.0 * s))
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_PANEL * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)))
            .child(
                gpui::svg()
                    .path("titlebar/shield-alert.svg")
                    .flex_shrink_0()
                    .size(px(14.0 * s))
                    .text_color(gpui::rgb(0xec5357)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.0 * s))
                    .text_color(p.foreground)
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(150.0 * s))
                    .truncate()
                    .text_size(px(12.5 * s))
                    .text_color(p.muted)
                    .child(thread),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_pill_menu(cx);
                this.invoke(open.clone(), cx);
            }))
            .into_any_element()
    }

    /// The Approvals menu: every open card, oldest asked first.
    pub(super) fn approvals_menu_body(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let open: Vec<Value> = self
            .relayed_cards()
            .iter()
            .filter(|card| card["open"] == true)
            .cloned()
            .collect();
        if open.is_empty() {
            return None;
        }
        let count = open.len();
        let header = super::chat_pills::pill_menu_header(
            "titlebar/shield-check.svg",
            "Needs you",
            format!(
                "{count} {} waiting for you",
                if count == 1 { "thread" } else { "threads" }
            ),
            None,
            p,
        );
        let pinned = self.approvals_fit.list_room() >= APPROVALS_PIN_ROOM;
        let card_max = pinned.then(|| px(self.approvals_fit.list_room() * s));
        let cards = div()
            .flex()
            .flex_col()
            .gap(px(
                if open
                    .iter()
                    .all(|card| self.notice_of_relayed(card).is_some())
                {
                    2.0 * s
                } else {
                    8.0 * s
                },
            ))
            // Each is one line that opens its floating card (CDXC:Inbox 2026-12-26 on
            // `plain_notice`); what follows is for a card the Inbox has no row for now (a snoozed one).
            //
            // CDXC:SessionChat 2026-11-16 DECISION: User: a card's Yes / No stay pinned at its
            // bottom and only its command area scrolls. A card is as tall as what it says, up to
            // the room the menu has, and its body scrolls then (`tone_card`); several cards that
            // need more scroll as a list, none of them squeezed. Before, the card shrank with no
            // floor and its body clipped instead of scrolling, cutting off the buttons (the user's
            // screenshot of a long expanded command, 2026-11-16).
            .children(open.iter().map(|card| {
                if let Some(notice) = self.notice_of_relayed(card) {
                    return self.approvals_menu_row(card, &notice, p, cx);
                }
                div()
                    .id(gpui::SharedString::from(format!(
                        "relay-menu-card:{}",
                        text(card, "key")
                    )))
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .when_some(card_max, |card, max| card.max_h(max))
                    .flex()
                    .flex_col()
                    .child(self.relayed_approval_card(card, "menu", p, cx))
                    .into_any_element()
            }));
        let cards = div()
            .relative()
            .w_full()
            .child(cards)
            .child(self.watch_approvals_height(s, cx));
        let list = if count > 1 {
            self.approvals_fit
                .read_on
                .in_menu(
                    "chat-approvals-list",
                    div().child(cards),
                    8.0,
                    p,
                    Self::redraws_menu(cx),
                )
                .flex_1()
                .into_any_element()
        } else {
            div()
                .id("chat-approvals-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(cards)
                .into_any_element()
        };
        Some(super::chat_pills::pill_menu_column(
            "chat-approvals-menu",
            "Needs you",
            header,
            Some(list),
            None,
            p,
        ))
    }

    /// How many cards wait on the user, as the menu counts them.
    fn menu_cards(&self) -> usize {
        self.relayed_cards()
            .iter()
            .filter(|card| card["open"] == true)
            .count()
    }

    /// Draws the open menu again, for what is only known once it was laid out.
    fn redraws_menu(cx: &Context<Self>) -> impl Fn(&mut gpui::App) + 'static {
        let chat = cx.weak_entity();
        move |cx| {
            let _ = chat.update(cx, |_, cx| cx.notify());
        }
    }

    /// Measures the menu's cards after each layout, and has the menu follow when that changed
    /// (`pill_menu_changed`).
    fn watch_approvals_height(&self, s: f32, cx: &Context<Self>) -> AnyElement {
        let fit = self.approvals_fit.clone();
        let redraw = std::rc::Rc::new(Self::redraws_menu(cx));
        gpui::canvas(
            move |bounds, _, cx| {
                // Whole points, so a rounded window never leaves a sliver to scroll.
                let height = (f32::from(bounds.size.height) / s).ceil();
                if height > 0.0 && (fit.cards.replace(height) - height).abs() > 0.5 {
                    let redraw = redraw.clone();
                    cx.defer(move |cx| redraw(cx));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// The buttons a board row shows in place of its links while its thread's card waits: the
    /// thread card's own, small; a tooltip says what its choice changes. `wrap` (a Needs you card,
    /// coordinator_board/card.rs `board_dock_card`) lets them wrap onto more lines and cuts a label
    /// longer than the card ("Yes, and don't ask again for rm commands") at its end; the tooltip
    /// keeps it whole.
    ///
    /// CDXC:Tooltips 2026-12-26 DECISION:
    /// User, of the Approve button's hover text on a many-tool approval, which was the whole request: "i got a massive very thin and verrry tall tooltip. please fix this tooltip!!" An answer's button says at most what the button does, never the request: the row opens to its full text.
    ///
    /// CDXC:Autopilot 2026-12-24 DECISION:
    /// User, on the page "Inbox approvals: say when Autopilot is on it" (Q2707, "Show Autopilot's line"): "should but please move that "autopilot is looking at this" to be on the right of the allow and deny buttons not above them". The short Inbox row says it only while Autopilot decides (`deciding`, gx-chat-core `autopilot_card`); the full card keeps its own line with the buttons at its right end (`autopilot_card_line`). The phone matches.
    pub(super) fn board_relay_buttons(
        &self,
        card: &Value,
        chip_size: f32,
        wrap: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(card, "key");
        let question = [
            text(card, "title"),
            text(card, "codePreview"),
            text(card, "code"),
        ]
        .into_iter()
        .find(|part| !part.is_empty())
        .unwrap_or_default();
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .min_w_0()
            .when(wrap, |row| row.w_full().flex_wrap());
        for (index, choice) in card["choices"].as_array().into_iter().flatten().enumerate() {
            let label = text(choice, "label");
            let deny = text(choice, "tone") == "deny";
            let tip = text(choice, "tooltip");
            let tip = if label.chars().count() > CUT_LABEL {
                format!("{label}\n{tip}").trim_end().to_string()
            } else {
                tip
            };
            let tip = crate::app::window::native_modal_kit::button_tooltip(
                if tip.starts_with(&label) { "" } else { &label },
                &tip,
                "",
            );
            let action = json!({"type": "answerRelayedApproval", "key": key, "choice": index});
            let busy = card["busy"] == true;
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "board-relay:{key}:{index}"
                    )))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{label}: {question}"))
                    .when(!wrap, |chip| chip.flex_shrink_0())
                    .when(wrap, |chip| chip.min_w_0().max_w_full())
                    .h(px(22.0 * s))
                    .px(px(8.0 * s))
                    .flex()
                    .items_center()
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_PANEL * s))
                    .border(px(s))
                    .border_color(p.foreground.opacity(0.12))
                    .bg(p.foreground.opacity(0.05))
                    .text_size(px(chip_size * s))
                    .text_color(if deny {
                        gpui::rgb(0xec5357).into()
                    } else {
                        p.foreground
                    })
                    .when(busy, |chip| chip.opacity(0.5))
                    .when(!busy, |chip| {
                        chip.chat_cursor_pointer()
                            .hover(|style| style.bg(p.foreground.opacity(0.1)))
                    })
                    .when_some(tip, |chip, tip| chip.tooltip(tip))
                    .child(div().min_w_0().truncate().child(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !busy {
                            this.invoke(action.clone(), cx);
                        }
                    })),
            );
        }
        let autopilot = &card["autopilot"];
        if wrap && autopilot["deciding"] == true {
            row = row.child(
                div()
                    .min_w_0()
                    .pl(px(4.0 * s))
                    .truncate()
                    .text_size(px(12.5 * s))
                    .text_color(p.card_muted)
                    .child(text(autopilot, "text")),
            );
        }
        row.into_any_element()
    }
}
