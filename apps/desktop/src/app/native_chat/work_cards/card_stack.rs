//! The work cards in the chat: an item's update, what is moving, and a finished turn.

use super::*;

impl NativeChatView {
    /// A column of cards, or `None` when there are none. `gap` spaces them when given (an opened
    /// Quiet View line's rail, quiet_view.rs), already scaled.
    pub(in crate::app::native_chat) fn work_card_stack(
        &self,
        cards: &[&Value],
        gap: Option<f32>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        // A stack of work item update cards is spaced as the chat's other one-line cards are.
        let gap = gap.unwrap_or_else(|| {
            if cards.iter().all(|card| card["lead"].is_string()) {
                super::cards::SINGLE_LINE_CARD.stack_gap(p)
            } else {
                6.0 * p.scale
            }
        });
        (!cards.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(gap))
                .children(cards.iter().map(|card| {
                    let drawn = if card["kind"] == "moving" {
                        self.work_moving_row(card, p, cx)
                    } else if card["lead"].is_string() {
                        self.work_turn_card(card, p, cx)
                    } else if card["folded"] == true {
                        self.work_fold_line(card, p, cx)
                    } else {
                        self.work_card(card, p, cx)
                    };
                    // The ? pill's jump lands on an ask's card and flashes it (open_questions.rs).
                    let key = text(card, "key");
                    self.open_question_frame(Some(key.as_str()), drawn, p)
                }))
                .into_any_element()
        })
    }

    fn work_card(&self, card: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let key = text(card, "key");
        let (icon, color) = status_look(&text(card, "status"), p);
        let status = text(card, "statusLabel");
        let age = text(card, "age");
        let line = text(card, "line");
        let body = p.strengthened(p.prose);
        // On a narrow chat the status and age wrap under the title rather than squeeze it.
        let mut top = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0 * s))
            .min_h(px(PROSE_LINE_HEIGHT * s))
            .child(
                svg()
                    .path(icon)
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.0 * s))
                    .whitespace_normal()
                    .text_size(px(PROSE_SIZE * s))
                    .line_height(px(PROSE_LINE_HEIGHT * s))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(body)
                    .child(text(card, "title")),
            );
        let right = [status.as_str(), age.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        if !right.is_empty() {
            top = top.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(PROSE_SIZE * s))
                    .line_height(px(PROSE_LINE_HEIGHT * s))
                    .text_color(p.muted)
                    .child(right),
            );
        }
        let mut column = div()
            .id(gpui::SharedString::from(format!("work-card:{key}")))
            .role(gpui::Role::Group)
            .aria_label(format!("{}, {status}", text(card, "title")))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0 * s))
            .px(px(12.0 * s))
            .py(px(10.0 * s))
            .rounded(px(10.0 * s))
            .border_1()
            .border_color(p.input_border)
            .bg(p.card_panel)
            .child(top);
        if !line.is_empty() {
            column = column.child(
                div()
                    .pl(px(22.0 * s))
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(PROSE_SIZE * s))
                    .line_height(px(PROSE_LINE_HEIGHT * s))
                    .text_color(p.card_muted)
                    .child(line),
            );
        }
        // Each part a quiet link at the chat's size: its icon (the thread's agent logo, GitHub's
        // mark) and muted words, brightening and underlined on hover; a GitHub PR or issue says its
        // state in that state's colour. Parts wrap to another line, never cut (Q2205 A).
        let chips: Vec<AnyElement> = card["chips"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, chip)| self.work_card_part(chip, &format!("{key}:{index}"), p, cx))
            .collect();
        let busy = card["busy"] == true;
        // The dock's answers, the look every place shares (work_actions.rs).
        let answers: Vec<Value> = card["buttons"].as_array().cloned().unwrap_or_default();
        let buttons = self.work_answer_buttons(&key, &answers, busy, p, cx);
        if !chips.is_empty() || !buttons.is_empty() {
            column = column.child(
                div()
                    .pl(px(22.0 * s))
                    .pt(px(2.0 * s))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(14.0 * s))
                    .gap_y(px(4.0 * s))
                    .children(chips)
                    .when(!buttons.is_empty(), |row| {
                        row.child(
                            div()
                                .ml_auto()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0 * s))
                                .children(buttons),
                        )
                    }),
            );
        }
        // Dismiss and Snooze as the icon buttons every place shares (work_actions.rs).
        let actions = json!({ "dismiss": card["cancel"], "snooze": card["snooze"] });
        if let Some(icons) = self.work_action_icons(&key, &actions, "", false, p, cx) {
            column = column.child(div().pl(px(22.0 * s)).child(icons));
        }
        column.into_any_element()
    }

    /// One part of a card's bottom line (`chips` in gx-chat-core work_cards/actions.rs `item_chips`).
    /// A thread of an opened dock row as its agent's logo alone, at the left of the answers' line:
    /// its name (and state) is the tooltip, and a click opens the thread as the line's name did.
    pub(in crate::app::native_chat) fn work_thread_logo(
        &self,
        chip: &Value,
        id: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let label = text(chip, "label");
        let state = text(chip, "state");
        let command = chip["command"].clone();
        let agent = text(chip, "agentIcon");
        let (icon, icon_color) = if agent.is_empty() {
            (chip_icon("thread").to_string(), p.muted)
        } else {
            (
                format!("agent-icons/{agent}.svg"),
                super::new_session_welcome::brand_logo_color(&agent, p),
            )
        };
        let tip = if state.is_empty() {
            label.clone()
        } else {
            format!("{label}, {state}")
        };
        let tip_text = tip.clone();
        div()
            .id(gpui::SharedString::from(format!("work-thread-logo:{id}")))
            .size(px(28.0 * s))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .rounded(px(8.0 * s))
            .aria_label(tip)
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tip_text.clone()).build(window, cx)
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .when(command.is_object(), |logo| {
                logo.chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.08)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
            })
            .into_any_element()
    }

    pub(in crate::app::native_chat) fn work_card_part(
        &self,
        chip: &Value,
        id: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let kind = text(chip, "kind");
        let label = text(chip, "label");
        let command = chip["command"].clone();
        let agent = text(chip, "agentIcon");
        let state = text(chip, "state");
        let state_color = super::coordinator_board::tone_color(&text(chip, "tone"))
            .map_or(p.muted, |color| gpui::rgb(color).into());
        let (icon, icon_color) = match kind.as_str() {
            "thread" if !agent.is_empty() => (
                format!("agent-icons/{agent}.svg"),
                super::new_session_welcome::brand_logo_color(&agent, p),
            ),
            "github" => ("titlebar/brand-github.svg".to_string(), p.muted),
            "usageLimit" => (chip_icon(&kind).to_string(), state_color),
            _ => (chip_icon(&kind).to_string(), p.muted),
        };
        let label_color = if kind == "usageLimit" {
            state_color
        } else {
            p.card_muted
        };
        let tip = text(chip, "title");
        // A part that opens something wears the dotted underline a session name has on a message
        // card, faint at rest and full under the pointer (the user's "hovering on these kind of
        // links should put dotted underline below them so it's clear they are clickable").
        let words = div()
            .relative()
            .min_w_0()
            .whitespace_normal()
            .child(label.clone())
            .when(command.is_object(), |words| {
                words.hover(|style| style.text_color(p.foreground)).child(
                    super::inter_agent_message::session_name_underline(
                        format!("work-chip-underline:{id}"),
                        0.0,
                        0.0,
                        p.card_muted,
                        s,
                    ),
                )
            });
        div()
            .id(gpui::SharedString::from(format!("work-chip:{id}")))
            .flex()
            .max_w_full()
            .min_w_0()
            .items_center()
            .gap(px(6.0 * s))
            .min_h(px(PROSE_LINE_HEIGHT * s))
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s))
            .text_color(label_color)
            .when_some(
                crate::app::window::native_modal_kit::button_tooltip(&label, &tip, ""),
                |button, tip| button.tooltip(tip),
            )
            .aria_label(if state.is_empty() {
                label.clone()
            } else {
                format!("{label}, {state}")
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .child(words)
            .when(!state.is_empty(), |part| {
                part.child(div().flex_shrink_0().text_color(state_color).child(state))
            })
            .when(command.is_object(), |part| {
                part.chat_cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
            })
            .into_any_element()
    }

    /// Everything still running, as one quiet row ("Moving · 7" and their names) that opens to a
    /// list. Each row goes to that item's newest card (Q2166).
    fn work_moving_row(&self, card: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let key = text(card, "key");
        let open = self.expanded.contains(&key);
        let (icon, color) = status_look("moving", p);
        let toggle_key = key.clone();
        let body = p.strengthened(p.prose);
        let head = div()
            .id(gpui::SharedString::from(format!("work-moving:{key}")))
            .role(gpui::Role::Button)
            .aria_label(format!(
                "{}, {}",
                text(card, "title"),
                if open { "open" } else { "closed" }
            ))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .h(px(34.0 * s))
            .px(px(12.0 * s))
            .text_size(px(PROSE_SIZE * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.04)))
            .child(
                svg()
                    .path(if open {
                        "titlebar/chevron-down.svg"
                    } else {
                        "titlebar/chevron-right.svg"
                    })
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            // The same 14 px as the list's who-has-it icons under it (the user's "make this icon
            // bigger for the ones inside the list").
            .child(
                svg()
                    .path(icon)
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(color),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(body)
                    .child(text(card, "title")),
            )
            // Closed, it says who has what ("1 with you · 1 on GitHub · 5 threads"), what is
            // with the user in the question colour.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.card_muted)
                    .when(!open, |summary| {
                        summary
                            .children(
                                card["summaryParts"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .enumerate()
                                    .flat_map(|(index, part)| {
                                        let tone = super::coordinator_board::tone_color(&text(
                                            part, "tone",
                                        ))
                                        .map_or(p.card_muted, |color| gpui::rgb(color).into());
                                        [
                                            (index > 0)
                                                .then(|| " \u{b7} ".to_string().into_any_element()),
                                            Some(
                                                gpui::div()
                                                    .flex_shrink_0()
                                                    .text_color(tone)
                                                    .child(text(part, "text"))
                                                    .into_any_element(),
                                            ),
                                        ]
                                    })
                                    .flatten(),
                            )
                            .flex()
                            .gap(px(0.0))
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.expanded.remove(&toggle_key) {
                    this.expanded.insert(toggle_key.clone());
                }
                cx.notify();
            }));
        let mut column = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            // The work item cards' own background, border and radius.
            .rounded(px(10.0 * s))
            .border_1()
            .border_color(p.input_border)
            .bg(p.card_panel)
            .overflow_hidden()
            .child(head);
        if open {
            // The pane, capped at the transcript column. Not `transcript_text_width`: it asks the
            // transcript list for the minimap's gutter while that list is drawing this row.
            let width = self
                .bounds
                .get()
                .size
                .width
                .as_f32()
                .min(self.transcript_column_cap(p));
            let wide = width / s >= MOVING_TABLE_MIN_WIDTH;
            column = column.child(self.work_moving_list(card, wide, p, cx));
        }
        column.into_any_element()
    }

    /// The opened Moving list, grouped by who has each line of work (gx-chat-core `who_has`, which
    /// holds the user's Q2207): on a wide chat the compact table (Item, Where it stands, Who,
    /// Age), else rows with the full text; quiet group labels, no hairlines between rows.
    fn work_moving_list(
        &self,
        card: &Value,
        wide: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(card, "key");
        let body = p.strengthened(p.prose);
        let mut list = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .px(px(12.0 * s))
            .pb(px(8.0 * s))
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s));
        if wide {
            list = list.child(
                div()
                    .flex()
                    .gap(px(16.0 * s))
                    .pt(px(2.0 * s))
                    .text_color(p.muted)
                    .child(
                        div()
                            .w(px(MOVING_ITEM_COLUMN * s))
                            .flex_shrink_0()
                            .child("Item"),
                    )
                    .child(div().flex_1().min_w_0().child("Where it stands"))
                    .child(
                        div()
                            .w(px(MOVING_AGE_COLUMN * s))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child("Age"),
                    ),
            );
        }
        let groups: Vec<&Value> = card["groups"].as_array().into_iter().flatten().collect();
        let mut current = String::new();
        for (index, row) in card["rows"].as_array().into_iter().flatten().enumerate() {
            let group = text(row, "group");
            if group != current {
                current = group.clone();
                let count = groups
                    .iter()
                    .find(|entry| entry["key"] == group.as_str())
                    .and_then(|entry| entry["count"].as_u64())
                    .unwrap_or(0);
                list = list.child(
                    div()
                        .pt(px(8.0 * s))
                        .pb(px(2.0 * s))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.muted)
                        .child(format!("{} \u{b7} {count}", text(row, "groupLabel"))),
                );
            }
            let command = row["command"].clone();
            let clickable = command.is_object();
            let line = text(row, "line");
            let who = &row["who"];
            let mut drawn = div()
                .id(gpui::SharedString::from(format!(
                    "work-moving-row:{key}:{index}"
                )))
                .role(gpui::Role::Button)
                .aria_label(format!("{}, {}", text(row, "title"), text(who, "label")))
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .py(px(4.0 * s))
                .rounded(px(6.0 * s));
            drawn = if wide {
                drawn
                    .gap(px(16.0 * s))
                    .child(
                        div()
                            .w(px(MOVING_ITEM_COLUMN * s))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .child(list_title(row, &key, index, clickable, body, p)),
                            )
                            .child(who_line(who, p)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_color(p.card_muted)
                            .child(line),
                    )
                    .child(
                        div()
                            .w(px(MOVING_AGE_COLUMN * s))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .text_color(p.muted)
                            .child(text(row, "age")),
                    )
            } else {
                drawn
                    .gap(px(8.0 * s))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .child(list_title(row, &key, index, clickable, body, p)),
                            )
                            .child(who_line(who, p))
                            .when(!line.is_empty(), |cell| {
                                cell.child(
                                    div()
                                        .whitespace_normal()
                                        .text_color(p.card_muted)
                                        .child(line.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(p.muted)
                            .child(text(row, "age")),
                    )
            };
            list = list.child(drawn.when(command.is_object(), |row| {
                row.chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.04)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
            }));
        }
        list.into_any_element()
    }

    /// What a coordinator's turn did to one of its work items, as the chat's other one-line cards
    /// look (the "Message from" card's shape, cards.rs `SINGLE_LINE_CARD`): the work items icon in
    /// the tile with the item's state mark as its badge, "Work item updated" then the item's title
    /// set apart and the line that changed, the time, and the state it is in as a pill. A click
    /// opens the item in the Work panel (`jumpToWorkCard`).
    fn work_turn_card(&self, card: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let shape = &*super::cards::SINGLE_LINE_CARD;
        let status = match text(card, "status").as_str() {
            "" => text(card, "foldStatus"),
            status => status.to_string(),
        };
        let (mark, color) = status_look(&status, p);
        let lead = text(card, "lead");
        let title = text(card, "title");
        let detail = text(card, "detail");
        let label = text(card, "statusLabel");
        let time = text(card, "time");
        let command = card["command"].clone();
        // The whole of it on hover, and what a click does.
        let mut said = if title.is_empty() {
            lead.clone()
        } else {
            format!("{lead}: {title}")
        };
        if !detail.is_empty() {
            said = format!("{said}\n{detail}");
        }
        if command.is_object() {
            said = format!("{said}\nClick to open it in the Work panel.");
        }
        let tip = said.clone();
        // The item's title is cut, never collapsed: on a tight row the time steps aside first
        // (cards.rs `title_fit`, the user's Q3300 A).
        let room_key = format!("work-turn-card:{}", text(card, "key"));
        let time_width = super::fonts::label_width(
            &time,
            &p.font,
            FontWeight::NORMAL,
            crate::app::window::native_modal_kit::UI_TEXT_TIME * s,
            cx,
        ) / s;
        let (fit, lead_width) = if title.is_empty() {
            (
                super::cards::TitleFit {
                    show_time: true,
                    show_marks: true,
                },
                0.0,
            )
        } else {
            let lead_width = super::fonts::label_width(
                &lead,
                &p.font,
                FontWeight(shape.title_weight),
                shape.title_size * s,
                cx,
            ) / s
                + 6.0;
            (
                shape.title_fit(
                    self.title_room.borrow().get(&room_key).copied(),
                    lead_width,
                    time_width,
                    0.0,
                ),
                lead_width,
            )
        };
        let show_time = !time.is_empty() && fit.show_time;
        let time_room = if show_time {
            time_width + super::cards::TITLE_ROW_GAP
        } else {
            0.0
        };
        let row = div()
            .h(px(shape.header_height(s)))
            .px(px(shape.padding_x * s))
            .flex()
            .items_center()
            .gap(px(super::cards::TITLE_ROW_GAP * s))
            .min_w_0()
            .child(
                shape
                    .tile("titlebar/layout-board-split.svg", p)
                    .child(shape.mark_badge(mark, color, p)),
            )
            .child(
                shape
                    .title(div().relative().flex_1().min_w_0().flex().items_center(), p)
                    .gap(px(6.0 * s))
                    .overflow_hidden()
                    .when(!title.is_empty(), |row| {
                        row.child(super::cards::title_room_probe(
                            self.title_room.clone(),
                            room_key,
                            time_room,
                            lead_width,
                            time_width,
                            0.0,
                            fit,
                            s,
                            if !self.in_subagent {
                                self.transcript_host
                                    .as_ref()
                                    .map(|host| host.entity_id())
                                    .unwrap_or_else(|| cx.entity_id())
                            } else {
                                cx.entity_id()
                            },
                        ))
                    })
                    // The lead-in is quieter than the item's title it names; alone (a turn that
                    // changed many items) it is the title.
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_color(if title.is_empty() {
                                p.foreground
                            } else {
                                p.card_muted
                            })
                            .child(lead),
                    )
                    .when(!title.is_empty(), |line| {
                        line.child(
                            div()
                                .flex_shrink(1.0)
                                .min_w(px(shape.name_min() * s))
                                .truncate()
                                .text_color(p.foreground)
                                .child(title),
                        )
                    })
                    // The line that changed gives way first.
                    .when(!detail.is_empty(), |line| {
                        line.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(13.0 * s))
                                .text_color(p.muted)
                                .child(detail.replace('\n', " ")),
                        )
                    }),
            )
            .when(show_time, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME * s))
                        .text_color(p.muted)
                        .child(time),
                )
            })
            .when(!label.is_empty(), |row| {
                row.child(shape.pill(None, Some(label), color, p))
            });
        let hover = super::cards::card_hover_fill(p);
        shape
            .shell(div(), p)
            .id(gpui::SharedString::from(format!(
                "work-turn-card:{}",
                text(card, "key")
            )))
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .role(gpui::Role::Button)
            .aria_label(said)
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
            })
            .child(row)
            .when(command.is_object(), |card| {
                card.chat_cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
            })
            .into_any_element()
    }

    /// An item's earlier card, or a settled ask: one quiet line, its status's glyph, what that turn
    /// did, and when.
    fn work_fold_line(&self, card: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let status = match text(card, "foldStatus").as_str() {
            "" => text(card, "status"),
            status => status.to_string(),
        };
        let (icon, color) = status_look(&status, p);
        let words = text(card, "foldText");
        let outcome = text(card, "foldOutcome");
        let command = card["command"].clone();
        let tooltip = if outcome.is_empty() {
            words.clone()
        } else {
            format!("{words} \u{b7} {outcome}")
        };
        div()
            .id(gpui::SharedString::from(format!(
                "work-fold:{}",
                text(card, "key")
            )))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .h(px(34.0 * s))
            .px(px(12.0 * s))
            .rounded(px(8.0 * s))
            .border_1()
            .border_color(p.input_border.opacity(0.7))
            .text_size(px(PROSE_SIZE * s))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(color.opacity(0.8)),
            )
            // The question or title gives way; the outcome and time stay whole.
            .child(
                div()
                    .flex_1()
                    .min_w(px(48.0 * s))
                    .truncate()
                    .text_color(p.card_muted)
                    .child(words),
            )
            .when(!outcome.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(320.0 * s))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.card_muted)
                        .child(outcome),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.muted)
                    .child(text(card, "time")),
            )
            // A turn's line opens the Work panel at the first line of work it names.
            .when(command.is_object(), |line| {
                line.chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.04)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
            })
            .into_any_element()
    }
}
