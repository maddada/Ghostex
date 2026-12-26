use ghostex_gx_chat_core::extras::inbox_hints;

use super::*;

pub(super) const BAR_HEIGHT: f32 = 60.0;

impl NativeChatView {
    /// The bar at the window's bottom, in the same place on every card: Later, Snooze and
    /// Dismiss (an ask's), then the card's own next step (Reply, Seen, Go to the asks, Back to the
    /// chat). An ask's answers stand right above it (answers.rs).
    pub(super) fn catch_up_bar(
        &mut self,
        value: &Value,
        phase: &str,
        has_page: bool,
        foot: Option<(Vec<AnyElement>, Vec<AnyElement>)>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let fills = p.neutral_button_fills();
        let mut left: Vec<AnyElement> = Vec::new();
        let mut right: Vec<AnyElement> = Vec::new();
        let (foot_lead, foot_buttons) = foot.unwrap_or_default();
        // A done item opened again from the list.
        let looking = value["looking"] == true;
        match phase {
            "status" => {
                let card = value["card"].clone();
                let key = text(&card, "key");
                let read_hint = text(&card, "readHint");
                if self.catch_up_snoozing(&key) {
                    left = self.catch_up_snooze_lengths(&card["snooze"], fills, p, cx);
                } else {
                    // Seen somewhere else, it is not in the Inbox any more: only Next is left.
                    let elsewhere = card["gone"]["elsewhere"] == true;
                    if !elsewhere {
                        left.push(key_button(
                            "inbox-catch-up-later",
                            &text(&card, "laterLabel"),
                            if looking {
                                "Go back to where you were"
                            } else {
                                "Keep it in your Inbox for later"
                            },
                            &bound_key("catchUpLater"),
                            !looking,
                            card["later"].clone(),
                            fills,
                            p,
                            cx,
                        ));
                    }
                    left.extend(self.catch_up_snooze_button(&key, &card["snooze"], p, cx));
                    // A to-do style status: its link and Details, then Reply and Seen.
                    right.extend(foot_lead);
                    right.extend(foot_buttons);
                    right.extend(self.catch_up_reply_button(&card, fills, p, cx));
                    right.push(key_button(
                        "inbox-catch-up-read",
                        &text(&card, "readLabel"),
                        if looking && elsewhere {
                            "Go back to where you were"
                        } else if looking {
                            read_hint.as_str()
                        } else if elsewhere {
                            "Go on to the next one"
                        } else if card["review"].is_object() {
                            "Approve it and go on"
                        } else {
                            "Mark it seen and go on"
                        },
                        &bound_key("catchUpRead"),
                        false,
                        card["read"].clone(),
                        next_fills(p),
                        p,
                        cx,
                    ));
                }
            }
            "ask" => {
                let ask = value["ask"].clone();
                let key = text(&ask, "key");
                if self.catch_up_snoozing(&key) {
                    left = self.catch_up_snooze_lengths(&ask["snooze"], fills, p, cx);
                } else {
                    // A notice opened from its row has no Later: closing it leaves it in the Inbox.
                    left.extend(ask["later"].is_object().then(|| {
                        key_button(
                            "inbox-catch-up-ask-later",
                            &text(&ask["later"], "label"),
                            if looking {
                                "Go back to where you were"
                            } else if ask["gone"].is_object() {
                                "Go on to the next one"
                            } else {
                                "Skip it; it stays in your Inbox"
                            },
                            &bound_key("catchUpLater"),
                            !looking,
                            ask["later"]["command"].clone(),
                            fills,
                            p,
                            cx,
                        )
                    }));
                    left.extend(self.catch_up_snooze_button(&key, &ask["snooze"], p, cx));
                    if ask["dismiss"].is_object() {
                        let command = ask["dismiss"]["command"].clone();
                        let label = text(&ask["dismiss"], "label");
                        left.push(
                            plain_button("inbox-catch-up-dismiss", &label, quiet_fills(p), p)
                                .with_tip(dismiss_tip(&label))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke(command.clone(), cx)
                                }))
                                .into_any_element(),
                        );
                    }
                    if ask["restore"].is_object() {
                        right.push(key_button(
                            "inbox-catch-up-restore",
                            &text(&ask["restore"], "label"),
                            &text(&ask["restore"], "hint"),
                            &bound_key("catchUpRead"),
                            false,
                            ask["restore"]["command"].clone(),
                            next_fills(p),
                            p,
                            cx,
                        ));
                    } else if ask["gone"].is_object() {
                        // Its page was taken back: Next (the left key) moves on.
                    } else if has_page {
                        // The page has its own Submit, which moves on.
                    } else if foot_buttons.is_empty()
                        && ask["row"]["needs"] == true
                        && ask["row"]["kind"] != "secret"
                        && !ask["answers"].is_array()
                    {
                        right.push(quiet_text(
                            "Press \u{21b5} to answer it in its own window",
                            p,
                        ));
                    }
                    // Its floating card's foot: threads, a link, Details and the answers no
                    // numbered list shows (a pick of several, Open for a thread that waits).
                    right.extend(foot_lead);
                    right.extend(foot_buttons);
                    right.extend(self.catch_up_reply_button(&ask["row"], fills, p, cx));
                }
            }
            "pause" => {
                let pause = &value["pause"];
                let stop = pause["stop"]["command"].clone();
                let hint = |button: &Value, usual: &str| match text(button, "hint") {
                    hint if hint.is_empty() => usual.to_string(),
                    hint => hint,
                };
                left.push(
                    quiet_button("inbox-catch-up-stop", &text(&pause["stop"], "label"), p)
                        .with_tip(&hint(&pause["stop"], "Close; the asks stay in your Inbox"))
                        .on_click(cx.listener(move |this, _, _, cx| this.invoke(stop.clone(), cx)))
                        .into_any_element(),
                );
                right.push(key_button(
                    "inbox-catch-up-go",
                    &text(&pause["go"], "label"),
                    &hint(&pause["go"], "Go on to the pings"),
                    &bound_key("catchUpRead"),
                    false,
                    pause["go"]["command"].clone(),
                    next_fills(p),
                    p,
                    cx,
                ));
            }
            _ => {
                let end = &value["end"];
                let next = &end["next"];
                right.push(key_button(
                    "inbox-catch-up-back",
                    &text(&end["back"], "label"),
                    "Close Catch up",
                    if next.is_object() { "" } else { "\u{21b5}" },
                    false,
                    end["back"]["command"].clone(),
                    fills,
                    p,
                    cx,
                ));
                if next.is_object() {
                    right.push(key_button(
                        "inbox-catch-up-look-at-finished",
                        &text(next, "label"),
                        "Go through what finished",
                        "\u{21b5}",
                        false,
                        next["command"].clone(),
                        next_fills(p),
                        p,
                        cx,
                    ));
                }
            }
        }
        div()
            .id("inbox-catch-up-bar")
            .relative()
            .child(crate::app::element::page_cover())
            .w_full()
            .flex_shrink_0()
            .min_h(px(BAR_HEIGHT * s))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(8.0 * s))
            .px(px(18.0 * s))
            .pt(px(12.0 * s))
            .pb(px(14.0 * s))
            .children(left)
            .children(right)
            .into_any_element()
    }

    /// Whether the bar shows the Snooze lengths of the item `key`.
    fn catch_up_snoozing(&self, key: &str) -> bool {
        !key.is_empty() && self.board.catch_up_snooze.as_deref() == Some(key)
    }

    /// Snooze, on every item that can wait: its press swaps the bar for the lengths.
    fn catch_up_snooze_button(
        &self,
        key: &str,
        lengths: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !lengths.is_array() {
            return None;
        }
        let s = p.scale;
        let key = key.to_string();
        Some(
            plain_button("inbox-catch-up-snooze", "Snooze", quiet_fills(p), p)
                .with_tip_key("Hide it, then bring it back later", "inboxSnooze")
                .child(
                    svg()
                        .path("titlebar/chevron-down.svg")
                        .size(px(12.0 * s))
                        .text_color(p.card_muted),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.board.catch_up_snooze = Some(key.clone());
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// "Snooze for", every length and Cancel.
    fn catch_up_snooze_lengths(
        &self,
        lengths: &Value,
        fills: super::super::appearance::ChatButtonFills,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let mut left = vec![quiet_text("Snooze for", p)];
        for (index, length) in lengths.as_array().into_iter().flatten().enumerate() {
            if length["separator"] == true {
                left.push(
                    gpui::div()
                        .flex_shrink_0()
                        .w(px(1.0))
                        .h(px(16.0 * s))
                        .bg(p.border)
                        .into_any_element(),
                );
                continue;
            }
            let command = length["command"].clone();
            let custom = length["custom"] == true;
            let label = text(length, "label");
            let tip = if custom {
                "Pick when it comes back".to_string()
            } else if length["indefinite"] == true {
                "It stays in Snoozed until you bring it back".to_string()
            } else {
                format!("Bring it back in {label}")
            };
            left.push(
                plain_button(("inbox-catch-up-snooze-length", index), &label, fills, p)
                    .with_tip(&tip)
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            if custom {
                                this.show_snooze_picker_at(
                                    command.clone(),
                                    event.position(),
                                    window,
                                    cx,
                                );
                                return;
                            }
                            this.board.catch_up_snooze = None;
                            this.invoke(command.clone(), cx);
                        }),
                    )
                    .into_any_element(),
            );
        }
        left.push(
            quiet_button("inbox-catch-up-snooze-cancel", "Cancel", p)
                .with_tip("Don't snooze it")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.board.catch_up_snooze = None;
                    cx.notify();
                }))
                .into_any_element(),
        );
        left
    }

    /// CDXC:Coordinators 2026-12-10 DECISION:
    /// User (W281 follow-up, #1553): a Reply button in Catch up next to Done, "behaving like the Inbox reply arrow (including the \"Reply in the chat\" setting from #771)", so replying needs no Pop out first. It is the bar's last button on an ask whose row can be replied to: the reply box at the press, or with Reply in the chat on, the reply goes into the chat box and Catch up closes so the chat box can be typed in (the row's floating panel steps aside the same way). Once replied it shows the words sent and takes no second reply, as the row's arrow does. The phone matches (InboxCatchUp.tsx).
    fn catch_up_reply_button(
        &self,
        row: &Value,
        fills: super::super::appearance::ChatButtonFills,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let reply = row["reply"].clone();
        if !reply.is_object() {
            return None;
        }
        let s = p.scale;
        let replied = text(row, "replied");
        let answer = Self::reply_answer(&reply, &replied, false);
        let picked = answer["picked"] == true;
        let label = if picked {
            format!("Replied: {}", text(&answer, "label"))
        } else {
            "Reply".to_string()
        };
        let in_chat = self.snapshot["inboxReplyInChat"] == true;
        let close = self.inbox_catch_up()["close"].clone();
        Some(
            plain_button("inbox-catch-up-reply", &label, fills, p)
                .child(
                    svg()
                        .path(if picked {
                            "titlebar/check.svg"
                        } else {
                            "titlebar/arrow-back-up.svg"
                        })
                        .size(px(13.0 * s))
                        .flex_shrink_0()
                        .text_color(p.card_muted),
                )
                .when(picked, |button| button.opacity(0.6))
                .with_tip_key(
                    if picked {
                        "Already replied"
                    } else if in_chat {
                        "Reply in the chat box"
                    } else {
                        "Write a reply and send it"
                    },
                    "catchUpReply",
                )
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        if picked {
                            return;
                        }
                        let at = event.position();
                        let command = json!({
                            "question": reply.clone(),
                            "at": [f32::from(at.x), f32::from(at.y)],
                        });
                        if this.snapshot["inboxReplyInChat"] == true {
                            this.invoke(close.clone(), cx);
                        }
                        this.open_row_reply(&command, window, cx);
                    }),
                )
                .into_any_element(),
        )
    }
}
