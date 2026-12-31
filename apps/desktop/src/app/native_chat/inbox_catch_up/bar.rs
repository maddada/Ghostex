//! The bar under every card: four seats that never move (gx-chat-core inbox_catch_up/seats.rs), and
//! right above it what a card has beside them.

use super::seats::{SEATS_GAP, WORDS_FROM, seat_sizes};
use super::*;

pub(super) const BAR_HEIGHT: f32 = 60.0;
pub(super) const BAR_FOOT: f32 = 14.0;
/// What the bar keeps free at its sides.
const BAR_EDGE: f32 = 18.0;

/// What a seat shows: its word, what it says on hover, and a picture or its key beside the word.
#[derive(Default)]
struct Seat {
    id: &'static str,
    /// Its share of the bar, and whether its picture and key have room.
    width: f32,
    roomy: bool,
    label: String,
    hint: String,
    hotkey: Option<&'static str>,
    /// The key itself after the word, instead of in the hint only.
    key: String,
    icon: Option<&'static str>,
    icon_after: Option<&'static str>,
    /// A picture in the word's place.
    only: Option<&'static str>,
    main: bool,
    /// Several words, which take the seat's whole room.
    words: bool,
    /// The card has nothing for it.
    dimmed: bool,
}

impl Seat {
    fn draw(self, p: &ChatAppearance) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        let picture = |path: &'static str| {
            svg()
                .path(path)
                .size(px(13.0 * s))
                .flex_shrink_0()
                .text_color(p.card_muted)
        };
        let fills = if self.main {
            next_fills(p)
        } else {
            p.neutral_button_fills()
        };
        let edge = if self.roomy && !self.words { 6.0 } else { 3.0 };
        let small = !self.roomy || (self.words && self.width < WORDS_FROM);
        let button = div()
            .id(self.id)
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .w(px(self.width * s))
            .h(px(BUTTON_HEIGHT * s))
            .flex_shrink_0()
            .px(px(edge * s))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.0 * s))
            .rounded(px(BUTTON_RADIUS * s))
            .border_1()
            .text_color(p.foreground)
            .chat_filled(fills, !self.dimmed)
            .when(small, |seat| seat.text_size(px(12.5 * s)))
            .children(self.icon.filter(|_| self.roomy).map(picture))
            .child(match self.only {
                Some(path) => picture(path)
                    .size(px(16.0 * s))
                    .text_color(p.foreground)
                    .into_any_element(),
                None => (div().min_w_0().truncate().child(self.label)).into_any_element(),
            })
            .children(self.icon_after.filter(|_| self.roomy).map(picture))
            .when(self.roomy && !self.key.is_empty(), |seat| {
                seat.child(key_cap(&self.key, p))
            });
        if self.dimmed {
            return button.opacity(0.4);
        }
        let button = button.chat_cursor_pointer();
        match self.hotkey {
            _ if self.hint.is_empty() => button,
            Some(hotkey) => button.with_tip_key(&self.hint, hotkey),
            None => button.with_tip(&self.hint),
        }
    }
}

impl NativeChatView {
    /// The seats in `room`, over them `beside`: what a card has that no seat is for (its threads, a
    /// pick of several). A notice on its own has only the seats it needs, as nothing comes after it.
    pub(super) fn catch_up_bar(
        &mut self,
        value: &Value,
        room: f32,
        beside: Vec<AnyElement>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let item = match text(value, "phase").as_str() {
            "status" => &value["card"],
            "ask" => &value["ask"],
            _ => &Value::Null,
        };
        let key = text(item, "key");
        let seats = &value["seats"];
        let more = &seats["more"];
        let mut beside = beside;
        if more.is_object() {
            let command = more["command"].clone();
            beside.push(
                plain_button(
                    "inbox-catch-up-more",
                    &text(more, "label"),
                    quiet_fills(p),
                    p,
                )
                .with_tip(&text(more, "hint"))
                .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
                .into_any_element(),
            );
        }
        let snoozing = seats["snooze"]["lengths"].is_array() && self.catch_up_snoozing(&key);
        let bar = if snoozing {
            let fills = p.neutral_button_fills();
            self.catch_up_snooze_lengths(&seats["snooze"]["lengths"], fills, p, cx)
        } else {
            self.catch_up_seats(value, &key, room, p, cx)
        };
        div()
            .id("inbox-catch-up-bar")
            .relative()
            .child(crate::app::element::page_cover())
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .when(!beside.is_empty(), |bar| {
                bar.child(
                    div()
                        .w_full()
                        .pt(px(8.0 * s))
                        .px(px(18.0 * s))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0 * s))
                        .children(beside),
                )
            })
            .child(
                div()
                    .w_full()
                    .min_h(px(BAR_HEIGHT * s))
                    .flex()
                    // The lengths of Snooze can take two lines, the seats never do.
                    .when(snoozing, |bar| bar.flex_wrap())
                    .items_center()
                    .justify_center()
                    .gap(px(SEATS_GAP * s))
                    .px(px(BAR_EDGE * s))
                    .pt(px(12.0 * s))
                    .pb(px(BAR_FOOT * s))
                    .children(bar),
            )
            .into_any_element()
    }

    fn catch_up_seats(
        &self,
        value: &Value,
        key: &str,
        room: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let seats = &value["seats"];
        // The panel's edges take a pixel each.
        let sizes = seat_sizes((room - 2.0) / s - 2.0 * BAR_EDGE);
        let empty = |width: f32| {
            div()
                .w(px(width * s))
                .h(px(BUTTON_HEIGHT * s))
                .flex_shrink_0()
                .into_any_element()
        };
        let plain = |id: &'static str, seat: &Value| Seat {
            id,
            width: sizes.seat,
            roomy: sizes.roomy,
            label: text(seat, "label"),
            hint: text(seat, "hint"),
            main: seat["main"] == true,
            ..Seat::default()
        };
        // One that only runs its command.
        let runs = |seat: Seat, command: &Value, cx: &mut Context<Self>| {
            let command = command.clone();
            Seat {
                dimmed: !command.is_object(),
                ..seat
            }
            .draw(p)
            .when(command.is_object(), |seat| {
                seat.on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
            })
        };
        let mut bar: Vec<Option<AnyElement>> = Vec::new();
        let later = &seats["later"];
        let left = later.is_object().then(|| {
            let seat = Seat {
                key: bound_key("catchUpLater"),
                ..plain("inbox-catch-up-later", later)
            };
            runs(seat, &later["command"], cx).into_any_element()
        });
        let snooze = &seats["snooze"];
        let snooze = snooze.is_object().then(|| {
            let has = snooze["lengths"].is_array();
            let key = key.to_string();
            let button = Seat {
                hotkey: Some("inboxSnooze"),
                icon_after: Some("titlebar/chevron-down.svg"),
                dimmed: !has,
                ..plain("inbox-catch-up-snooze", snooze)
            }
            .draw(p)
            .when(has, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.board.catch_up_snooze = Some(key.clone());
                    cx.notify();
                }))
            });
            button.into_any_element()
        });
        bar.push(left.or(snooze));
        let reply = &seats["reply"];
        bar.push(reply.is_object().then(|| {
            let seat = Seat {
                hotkey: Some("catchUpReply"),
                ..plain("inbox-catch-up-reply", reply)
            };
            self.catch_up_reply_seat(reply, seat, p, cx)
        }));
        let fourth = &seats["fourth"];
        bar.push(fourth.is_object().then(|| {
            let link = fourth["link"] == true;
            let seat = Seat {
                hotkey: link.then_some("catchUpOpenLink"),
                ..plain("inbox-catch-up-fourth", fourth)
            };
            let action = match text(value, "phase").as_str() {
                "status" => &value["card"]["row"]["statusAction"],
                _ => &value["ask"]["row"]["statusAction"],
            };
            let menu = if link {
                super::super::dock_ask_modal::link_menu(action)
            } else {
                Vec::new()
            };
            let button = runs(seat, &fourth["command"], cx).when(!menu.is_empty(), |button| {
                button.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        chat.show_page_card_menu(menu.clone(), event.position, window, cx);
                    }),
                )
            });
            button.into_any_element()
        }));
        let next = &seats["next"];
        let ends = text(value, "phase") == "end";
        bar.push(next.is_object().then(|| {
            let command = next["command"].clone();
            let seat = Seat {
                width: sizes.last,
                only: next["icon"]
                    .is_string()
                    .then_some("titlebar/arrow-right.svg"),
                key: match ends {
                    _ if next["icon"].is_string() => String::new(),
                    // Enter goes on to what finished instead, while that is offered.
                    true if value["end"]["next"].is_object() => String::new(),
                    true => "\u{21b5}".to_string(),
                    false => bound_key("catchUpRead"),
                },
                ..plain("inbox-catch-up-next", next)
            };
            let button = seat.draw(p).on_click(cx.listener(move |this, _, _, cx| {
                // The end came up under a press meant for the card before it: closing now would
                // take the last answer's Undo with it.
                if !ends || this.look().settled() {
                    this.invoke(command.clone(), cx);
                }
            }));
            button.into_any_element()
        }));
        let last = bar.len() - 1;
        bar.into_iter()
            .enumerate()
            .map(|(place, seat)| match seat {
                Some(seat) => seat,
                None => empty(if place == last {
                    sizes.last
                } else {
                    sizes.seat
                }),
            })
            .collect()
    }

    /// Whether the bar shows the Snooze lengths of the item `key`.
    fn catch_up_snoozing(&self, key: &str) -> bool {
        !key.is_empty() && self.board.catch_up_snooze.as_deref() == Some(key)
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
            } else if length["skip"] == true {
                text(length, "hint")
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
    /// User (W281 follow-up, #1553): a Reply button in Catch up next to Done, "behaving like the Inbox reply arrow (including the \"Reply in the chat\" setting from #771)", so replying needs no Pop out first. It opens the reply box at the press, or with Reply in the chat on, the reply goes into the chat box and Catch up closes so the chat box can be typed in (the row's floating panel steps aside the same way). Once replied it shows the words sent on hover and takes no second reply, as the row's arrow does. The phone matches (InboxCatchUp.tsx).
    fn catch_up_reply_seat(
        &self,
        row: &Value,
        seat: Seat,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reply = row["reply"].clone();
        let answer = Self::reply_answer(&reply, &text(row, "replied"), false);
        let picked = reply.is_object() && answer["picked"] == true;
        let in_chat = self.replies_in_chat(&reply);
        // Add to Chat takes the seat's whole room: its word stands alone.
        let word_only = reply["toChat"] == true && !picked;
        let close = self.inbox_catch_up()["close"].clone();
        let hint = if picked {
            format!("Replied: {}", text(&answer, "label"))
        } else if in_chat {
            "Reply in the chat box".to_string()
        } else {
            "Write a reply and send it".to_string()
        };
        Seat {
            icon_after: (!word_only).then_some(if picked {
                "titlebar/check.svg"
            } else {
                "titlebar/arrow-back-up.svg"
            }),
            label: match word_only {
                true => ghostex_i18n::tr(&seat.label).to_string(),
                false => seat.label.clone(),
            },
            dimmed: !reply.is_object(),
            words: word_only,
            hint,
            ..seat
        }
        .draw(p)
        .when(picked, |button| button.opacity(0.6))
        .when(reply.is_object() && !picked, |button| {
            button.on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let at = event.position();
                    let command = json!({
                        "question": reply.clone(),
                        "at": [f32::from(at.x), f32::from(at.y)],
                    });
                    if in_chat {
                        this.invoke(close.clone(), cx);
                    }
                    this.open_row_reply(&command, window, cx);
                }),
            )
        })
        .into_any_element()
    }
}
