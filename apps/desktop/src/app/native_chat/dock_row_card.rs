//! A dock row's card content, as its floating panel draws it (dock_ask_modal.rs): the mark and
//! title, the whole text, and the foot's lead (item pills, threads, a status's link) and buttons
//! (answers, Reply, Details). Catch up draws the same parts inside its card (inbox_catch_up.rs),
//! the lead and buttons in its bar.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::dock_ask_modal::title_markdown;
use super::floating_card::{CARD_PAD_X, CARD_TITLE_LINE, CARD_TITLE_SIZE, CARD_WIDTH};
use super::work_cards::{OPENED_ROW_GAP, answers_divider, pill_fit, pill_widths};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;

/// The title's size in Catch up, whose card has the room of a page.
pub(super) const CATCH_UP_TITLE_SIZE: f32 = 20.0;
pub(super) const CATCH_UP_TITLE_LINE: f32 = 27.0;

/// Where the parts are drawn: the floating panel, or Catch up's card.
#[derive(Clone, Copy)]
pub(super) struct RowCardLook {
    /// Drawn in Catch up: a press leaves no panel to close, and Details opens there.
    pub in_catch_up: bool,
    /// The row's answers (a to-do style status's Seen is Catch up's Read instead).
    pub answers: bool,
    /// The Reply icon (Catch up has its own Reply button).
    pub reply: bool,
}

impl RowCardLook {
    pub const PANEL: Self = Self {
        in_catch_up: false,
        answers: true,
        reply: true,
    };
}

pub(super) struct RowCardParts {
    /// The row's icon and status pill, for the floating panel's top band (`panel_band`); Catch up
    /// has none (its list marks the row, and its pill is in `head`).
    pub mark: Option<AnyElement>,
    pub head: gpui::Div,
    pub column: gpui::Div,
    pub has_body: bool,
    pub lead: Vec<AnyElement>,
    pub buttons: Vec<AnyElement>,
}

impl NativeChatView {
    /// A press on a part closes the floating panel as it goes; in Catch up it simply acts.
    fn row_card_closes(
        &self,
        look: RowCardLook,
        element: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        if look.in_catch_up {
            element
        } else {
            self.closes_panel(element, cx)
        }
    }

    /// Whether the card shows its text for agents, picked in its ⋯ menu.
    fn for_agents_open(&self, look: RowCardLook, key: &str) -> bool {
        if look.in_catch_up {
            self.board.catch_up_for_agents.as_deref() == Some(key)
        } else {
            self.board.dock_modal_for_agents
        }
    }

    /// The ⋯ menu's For agents: shows or hides the links and numbers of the item `key` on the card
    /// it is on, and opens its card first when only its row was on screen.
    pub(super) fn toggle_for_agents(&mut self, key: &str, cx: &mut Context<Self>) {
        let in_catch_up = text(&self.inbox_catch_up()["card"]["row"], "key") == key;
        if self.board.dock_modal.as_deref() == Some(key) {
            self.board.dock_modal_for_agents = !self.board.dock_modal_for_agents;
        } else if in_catch_up {
            let open = self.board.catch_up_for_agents.as_deref() == Some(key);
            self.board.catch_up_for_agents = (!open).then(|| key.to_string());
        } else {
            self.board.recent_back =
                self.board.dock_modal.as_deref() == Some(super::recent_panel::RECENT_HISTORY_KEY);
            self.open_dock_ask_modal_cx(key, cx);
            self.board.dock_modal_for_agents = true;
        }
        cx.notify();
    }

    /// The row's card, in parts: see the module's note.
    pub(super) fn dock_row_card_parts(
        &mut self,
        row: &Value,
        look: RowCardLook,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> RowCardParts {
        let s = p.scale;
        let row = row.clone();
        let key = text(&row, "key");
        let (icon, color) = super::work_cards::dock_row_mark(&row, p);
        let body = p.strengthened(p.prose);
        let busy = row["busy"] == true;
        let title = text(&row, "title");
        // The title under the band, whole.
        let (title_size, title_line) = if look.in_catch_up {
            (CATCH_UP_TITLE_SIZE, CATCH_UP_TITLE_LINE)
        } else {
            (CARD_TITLE_SIZE, CARD_TITLE_LINE)
        };
        // CDXC:Coordinators 2026-12-21 DECISION: Keep the status chip off the title
        // line so a long status cannot force individual words to wrap. (The floating panel's sits
        // in its top band: CDXC:Coordinators 2026-12-24 on `panel_mark`.)
        let availability = text(&row, "availability");
        // Catch up's card has the mark and the chip on its own first line.
        let word = super::inbox_statuses::suggestion_word(&row);
        let mark = (!look.in_catch_up).then(|| {
            let mark = Self::panel_mark(icon, color, &availability, p);
            let rating = super::row_rest::rating_mark(
                format!("dock-card-rating:{key}"),
                &row,
                px(14.0 * s),
                p.foreground,
                p.muted,
                p.light,
            );
            if word.is_empty() && rating.is_none() {
                return mark;
            }
            // Its rating and what it is about, beside its icon as on its row.
            div()
                .flex()
                .items_center()
                .gap(px(8.0 * s))
                .child(mark)
                .children(rating)
                .when(!word.is_empty(), |line| {
                    line.child(
                        div()
                            .text_size(px(14.0 * s))
                            .text_color(p.muted)
                            .child(word),
                    )
                })
                .into_any_element()
        });
        let head = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(4.0 * s))
            .when(!look.in_catch_up, |head| head.px(px(CARD_PAD_X * s)))
            .pb(px(10.0 * s))
            .child(
                div()
                    .id("dock-ask-title")
                    .role(gpui::Role::Heading)
                    .w_full()
                    .flex_shrink_0()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(self.text_view_look(
                        format!("dock-ask-title:{key}"),
                        title_markdown(&title, &row["titleRuns"]),
                        &Value::Null,
                        p,
                        super::rich_markdown::TextLook {
                            color: if look.in_catch_up { p.foreground } else { body },
                            semibold: !look.in_catch_up,
                            size: title_size,
                            line_height: title_line,
                            arrow: true,
                            quiet_links: true,
                        },
                        cx,
                    )),
            )
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(Self::panel_text_menu));

        // The text: the work it belongs to, the whole description, where it stands. It scrolls
        // when the panel is shorter than it.
        let (thread_chips, other_chips): (Vec<Value>, Vec<Value>) = if !row["waitedBy"].is_array() {
            row["chips"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .partition(|chip| chip["kind"] == "thread")
        } else {
            (Vec::new(), Vec::new())
        };
        let mut column = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0 * s))
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s));
        let mut has_text = false;
        if row["waitedBy"].is_array() {
            // An ask's own item, then the other items that wait on its answer: one line. With item
            // pills in the foot, only its other parts (the steps) are left here.
            let parts: Vec<AnyElement> = self
                .item_line(&key, &row, p, cx)
                .into_iter()
                .map(|part| self.row_card_closes(look, part, cx))
                .collect();
            if !parts.is_empty() {
                has_text = true;
                column = column.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(6.0 * s))
                        .line_height(px(20.0 * s))
                        .children(parts),
                );
            }
        } else {
            let chips: Vec<AnyElement> = other_chips
                .iter()
                .enumerate()
                .map(|(index, chip)| {
                    let part = self.work_card_part(chip, &format!("dock-ask:{key}:{index}"), p, cx);
                    self.row_card_closes(look, part, cx)
                })
                .collect();
            if !chips.is_empty() {
                has_text = true;
                column = column.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(14.0 * s))
                        .gap_y(px(2.0 * s))
                        .children(chips),
                );
            }
        }
        let body_lead = if has_text { OPENED_ROW_GAP - 2.0 } else { 0.0 };
        let detail = text(&row, "body");
        let mut first_body = true;
        // An approval's path and command, drawn as its row draws them (their hidden characters
        // marked, the start and end of a long one, a click copies it), never as Markdown: a
        // command's own backticks closed the code block it was written in and the rest of it was
        // drawn as live text here (CDXC:SessionChat 2026-11-29 in gx-chat-core
        // extras/dock_approvals.rs).
        let approval_command = (row["commandLines"] == true)
            .then(|| self.approval_command_column(&format!("dock-ask:{key}"), &row, false, p, cx))
            .flatten();
        let has_approval_command = approval_command.is_some();
        if let Some(block) = approval_command {
            column = column.child(div().w_full().min_w_0().mt(px(body_lead * s)).child(block));
            first_body = false;
        }
        if let Some(step) = self.plain_step(&row["step"], &format!("dock-ask:{key}"), p, cx) {
            let lead = if first_body { body_lead } else { 8.0 };
            column = column.child(div().w_full().min_w_0().mt(px(lead * s)).child(step));
            first_body = false;
        }
        let has_step = row["step"]["folds"] == true;
        if !detail.is_empty() {
            let body_lead = if has_approval_command || has_step {
                8.0
            } else {
                body_lead
            };
            first_body = false;
            column = column.child(div().mt(px(body_lead * s)).child(self.ask_markdown(
                &format!("dock-ask:{key}"),
                &detail,
                row["realBody"].as_str(),
                p.card_muted,
                PROSE_SIZE,
                PROSE_LINE_HEIGHT,
                p,
                cx,
            )));
        }
        // Which level asked, and the notice of "Stop asking in this chat" (approval_why.rs).
        let why = self.approval_why(&row["approvalWhy"], &format!("dock-ask:{key}"), p, cx);
        if let Some(why) = why {
            let lead = if first_body { body_lead } else { 8.0 };
            column = column.child(div().w_full().min_w_0().mt(px(lead * s)).child(why));
            first_body = false;
        }
        // How often a suggestion came up, and in which thread last.
        let found_by = text(&row, "foundBy");
        if !found_by.is_empty() {
            column = column.child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .mt(px(if first_body { body_lead } else { 10.0 } * s))
                    .text_color(p.muted)
                    .child(found_by),
            );
            first_body = false;
        }
        if let Some(reports) = self.suggestion_reports(&key, &row["reports"], p, cx) {
            column = column.child(
                div()
                    .w_full()
                    .min_w_0()
                    .mt(px(if first_body { body_lead } else { 10.0 } * s))
                    .child(reports),
            );
            first_body = false;
        }
        // What the agent asked to have checked, under a small label of its own.
        let what = text(&row["review"], "what");
        if !what.is_empty() {
            column = column.child(
                div()
                    .w_full()
                    .min_w_0()
                    .mt(px(if first_body { body_lead } else { 10.0 } * s))
                    .flex()
                    .flex_col()
                    .gap(px(2.0 * s))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.foreground)
                            .child(text(&row["review"], "whatLabel")),
                    )
                    .child(self.ask_markdown(
                        &format!("dock-ask-review:{key}"),
                        &what,
                        None,
                        p.card_muted,
                        PROSE_SIZE,
                        PROSE_LINE_HEIGHT,
                        p,
                        cx,
                    )),
            );
            first_body = false;
        }
        let details_body = text(&row, "detailsBody");
        let details_open = self.for_agents_open(look, &key);
        if !details_body.is_empty() && details_open {
            column = column.child(
                div()
                    .w_full()
                    .min_w_0()
                    .mt(px(if first_body { body_lead } else { 8.0 } * s))
                    .child(self.for_agents_box(
                        &key,
                        &details_body,
                        row["realDetailsBody"].as_str(),
                        p,
                        cx,
                    )),
            );
            first_body = false;
        }
        for (index, line) in row["detail"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|line| !line.is_empty())
            .enumerate()
        {
            column = column.child(
                div()
                    .min_w_0()
                    .when(first_body, |line| line.mt(px(body_lead * s)))
                    .child(self.text_view_look(
                        format!("dock-ask-detail:{key}:{index}"),
                        title_markdown(line, &Value::Null),
                        &Value::Null,
                        p,
                        super::rich_markdown::TextLook {
                            color: p.card_muted,
                            semibold: false,
                            size: PROSE_SIZE,
                            line_height: PROSE_LINE_HEIGHT,
                            arrow: true,
                            quiet_links: false,
                        },
                        cx,
                    )),
            );
            first_body = false;
        }
        // The approval's command is already above; its copy chip would show it twice.
        let command_strip = (!has_approval_command && !has_step)
            .then(|| self.needs_you_command_strip(&key, &row, false, false, p, cx))
            .flatten();
        let has_command_strip = command_strip.is_some();
        if let Some(strip) = command_strip {
            column = column.child(
                div()
                    .w_full()
                    .min_w_0()
                    .mt(px(if first_body { body_lead } else { 8.0 } * s))
                    .child(strip),
            );
            first_body = false;
        }
        let has_body = has_text || !first_body || has_command_strip;

        // The foot: item pills and threads at the left, the answers (never folded: the panel has
        // room to wrap them) and Reply after a divider at the right; Open / Reply for a row that
        // asks with no answers. Reply stays out of `closes_panel`: its box opens over the panel,
        // which closes once the reply is taken.
        let answers: Vec<Value> = row["buttons"].as_array().cloned().unwrap_or_default();
        let action = answers.is_empty() && row["needs"] == true;
        let reply_answer = ((!answers.is_empty() || (action && row["open"].is_object()))
            && row["reply"].is_object())
        .then(|| Self::reply_answer(&row["reply"], &text(&row, "replied"), busy));
        let mut buttons: Vec<AnyElement> = if !look.answers {
            // Catch up draws a to-do style status's Seen as its own Read.
            Vec::new()
        } else if action && !row["open"].is_object() && row["reply"].is_object() {
            if !look.reply {
                Vec::new()
            } else {
                // A question with no preset answers: its Reply as the same icon button.
                vec![self.dock_reply_icon(
                    &format!("dock-ask:{key}"),
                    &Self::reply_answer(&row["reply"], &text(&row, "replied"), busy),
                    busy,
                    p,
                    cx,
                )]
            }
        } else if action {
            let opens = row["open"].is_object();
            self.work_row_action(&key, &row, p, cx)
                .into_iter()
                .map(|button| {
                    if opens {
                        self.row_card_closes(look, button, cx)
                    } else {
                        button
                    }
                })
                .collect()
        } else {
            // A pick-several ask's Choices only opens its menu, so the panel stays; its Send
            // closes the panel (work_actions.rs `send_ask_picks`).
            let multiple = super::work_actions::answers_multiple(&answers);
            self.work_answer_buttons(&format!("dock-ask:{key}"), &answers, busy, p, cx)
                .into_iter()
                .map(|button| {
                    if multiple {
                        button
                    } else {
                        self.row_card_closes(look, button, cx)
                    }
                })
                .collect()
        };
        if let Some(answer) = reply_answer.as_ref().filter(|_| look.reply) {
            if !buttons.is_empty() {
                buttons.push(answers_divider(p));
            }
            // CDXC:Coordinators 2026-12-15 DECISION:
            // User, of the floating card's foot: "let's make the reply button an icon button with
            // tooltip instead of the word Reply to save space". Its row's Reply icon (`dock_reply_icon`).
            buttons.push(self.dock_reply_icon(&format!("dock-ask:{key}"), answer, busy, p, cx));
        }
        // CDXC:Coordinators 2026-12-23 DECISION: User, on the Catch up page, picked "Hide work
        // number": no work item chip on Catch up's bar. The floating card keeps it.
        let pills: Vec<Value> = row["itemPills"]
            .as_array()
            .filter(|_| !look.in_catch_up)
            .cloned()
            .unwrap_or_default();
        let stop = self.stop_asking_button(&row["approvalWhy"], &format!("dock-ask:{key}"), p, cx);
        let mut lead: Vec<AnyElement> = stop.into_iter().collect();
        lead.extend(
            self.item_pill_elements(
                &format!("dock-ask:{key}"),
                &pills,
                pill_fit(pill_widths(&pills, p, cx), CARD_WIDTH / 2.0),
                p,
                cx,
            )
            .into_iter()
            .map(|pill| self.row_card_closes(look, pill, cx)),
        );
        lead.extend(thread_chips.iter().enumerate().map(|(index, chip)| {
            let logo = self.work_thread_logo(chip, &format!("dock-ask:{key}:t{index}"), p, cx);
            self.row_card_closes(look, logo, cx)
        }));
        // Catch up has the link in its bar's own Open (inbox_catch_up/bar.rs).
        if row["suggestion"].is_null() && row["statusAction"].is_object() && !look.in_catch_up {
            if let Some(action_btn) = self.status_action_button(
                &format!("dock-ask:{key}:action"),
                &row["statusAction"],
                p,
                cx,
            ) {
                lead.push(action_btn);
            }
        }
        // A suggestion: Dismiss and Later at the left, Reply and Queue it at the right
        // (suggestion_card.rs). Catch up has all four itself: its bar's own Later, Dismiss and
        // Reply, and Queue it in the numbered list over it.
        if row["suggestion"].is_object() && !look.in_catch_up {
            (lead, buttons) = self.suggestion_foot(&key, &row["suggestion"], busy, p, cx);
        }
        RowCardParts {
            mark,
            head,
            column,
            has_body,
            lead,
            buttons,
        }
    }
}
