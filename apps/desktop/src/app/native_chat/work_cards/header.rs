//! The Inbox's header: its title, counts, buttons and menu.

use super::dock_lists::DockLists;
use super::*;

impl NativeChatView {
    /// The Inbox header (Q4680 B + E): `[inbox icon] Inbox [ghost count chips]`, ⋯ and chevron;
    /// the count chips only while the Inbox is folded (Q776 C below).
    /// Count chips sit clean at rest (no dotted underline); hovering a count chip lights up only
    /// that chip (pill background, subtle border, brighter label) and never lights up the collapse
    /// bar behind it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn work_dock_header(
        &self,
        lists: &DockLists,
        collapsible: bool,
        open: bool,
        hidden_in_core: bool,
        folded_for_room: bool,
        turned: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use ghostex_gx_chat_core::extras::work_panel::{
            ASKS_GROUP_NAME, ASKS_GROUP_PLURAL, ASKS_GROUP_SINGULAR, INBOX_FULL_NAME, INBOX_NAME,
        };
        let s = p.scale;
        // The docked Work panel has the Inbox, with its counts, buttons and menu (panel_inbox.rs).
        let in_panel = self.inbox_in_panel();
        let board = &self.snapshot["coordinatorBoard"];
        let counts: Vec<(&'static str, u64)> = if board.is_object() {
            let count_of = |id: &str| {
                board["pillCounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|pair| pair[0] == id)
                    .and_then(|pair| pair[1].as_u64())
                    .unwrap_or(0)
            };
            ["needs", "blocked", "moving"]
                .into_iter()
                .map(|id| (id, count_of(id)))
                .collect()
        } else {
            // The core's count leaves out the pings marked read (gx-chat-core `inbox_pings`).
            let needs = self.snapshot["workDock"]["pingCount"]
                .as_u64()
                .unwrap_or(lists.needs as u64);
            // What only the user may allow is a ping that counts as blocked, once.
            let asks = lists.owner_asks as u64;
            vec![
                ("needs", needs.saturating_sub(asks)),
                ("blocked", lists.blocked as u64 + asks),
            ]
        };
        // CDXC:Coordinators 2026-12-08 DECISION:
        // User, of the Inbox bar running past the chat's edge: "too filled and things overflowing
        // out which isn't supposed to happen", "The num of status pages doesn't matter on inbox bar
        // when there's no space like on phone or narrow screen. Also we should please move the
        // catch up button ... the gap between it and other buttons is not correct". They picked
        // Q776 C: the counts show only while the Inbox is folded (open, each section counts
        // itself), Catch up leaves the bar for the first row of the open Inbox and the first item
        // of the ⋯ menu, every item sits one even gap apart, and when the bar is short things drop
        // in a fixed order instead of overflowing: the statuses count, then the counts' words,
        // then the Inbox word, then In progress; pings and blocked always stay. Catch up came back
        // to the bar as a small ▶ with its count, always kept (Q1146 A, gx-chat-core
        // `inbox_catch_up`), so its room is taken before anything else is fitted.
        let counts: Vec<(&'static str, u64)> = if open || in_panel {
            Vec::new()
        } else {
            counts.into_iter().filter(|(_, count)| *count > 0).collect()
        };
        // CDXC:Coordinators 2026-12-16 DECISION:
        // User, of the gray file icon and its number on the Inbox bar: "remove this 1 status icon
        // and number here pls i dont think we need it". The bar no longer counts the unread
        // statuses; they still show in their own section of the open Inbox (inbox_statuses.rs).
        // Supersedes Q648's gray statuses number beside the pings.
        //
        // CDXC:Coordinators 2026-12-24 DECISION:
        // User (Q2483), of the closed bar: "show count". While the Inbox is folded the bar says
        // how many items wait in Review ("3 to review", gx-chat-core `inbox_review::bar`), after
        // the pings. The words drop with the other counts' words, the number stays. What is
        // finished is still not counted here.
        let counts: Vec<(&'static str, u64)> = {
            let mut counts = counts;
            let review = self.snapshot["workDock"]["reviewBar"]["count"]
                .as_u64()
                .filter(|count| *count > 0 && !open && !in_panel);
            if let Some(count) = review {
                let at = counts
                    .iter()
                    .position(|(group, _)| *group != "needs")
                    .unwrap_or(counts.len());
                counts.insert(at, ("review", count));
            }
            counts
        };
        let name_of = |group: &str, count: u64| match group {
            "needs" if count == 1 => ASKS_GROUP_SINGULAR,
            "needs" => ASKS_GROUP_PLURAL,
            "blocked" => "blocked",
            "review" => "to review",
            _ => "in progress",
        };
        let has_menu = !in_panel && self.snapshot["workDock"]["clearInbox"].is_object();
        let bar_width = match self.board.dock_width.get() {
            width if width > 0.0 => width,
            _ => DOCK_ROW_WIDTH_GUESS,
        };
        // The search's button, or its field while it is open (inbox_search.rs).
        let searching = open && self.board.inbox_search.is_some();
        let search_width = if searching {
            super::inbox_search::field_width(bar_width)
        } else {
            22.0
        };
        let fold_all = (open.then(|| self.work_dock_fold_all_button(lists, p, cx))).flatten();
        let bar_font = crate::assets::chat_working::VISUAL.font_size;
        let catch_up = if in_panel {
            Value::Null
        } else {
            catch_up_button(&self.snapshot["workDock"])
        };
        let catch_up_width = if catch_up.is_object() {
            let count = catch_up["count"].as_u64().unwrap_or(0);
            HEAD_CHIP_PAD * 2.0
                + 2.0
                + 12.0
                + if count > 0 {
                    4.0 + dock_text_width(&count.to_string(), bar_font, p, cx)
                } else {
                    0.0
                }
                + HEAD_GAP
        } else {
            0.0
        };
        // CDXC:Coordinators 2026-11-26 DECISION:
        // User, of the Inbox bar above the chat box: "keep inbox on the right side of the bar and
        // on the left side we should always have some text there with the spinner or an icon like
        // a circle when done or not started yet, so inbox and pings and in progress dont move to
        // the left in that bar and then to the right". The left side always has the status: the
        // spark and its words while working, the check and "Worked for 26s" when done, a circle
        // and "Idle" otherwise (`idle_line_in_bar`). The Inbox label and its counts stay at the
        // right end, and what they show is decided from the bar's width with room kept for a long
        // "Worked for" line, never from the status's own words, so nothing on the right moves or
        // changes as the status changes; a longer status is cut with an ellipsis. Supersedes the
        // status-less bar starting with the Inbox label at its left end. Since 2026-12-26 the folded
        // bar says "Can't reach <computer>" there instead (computer_row.rs).
        let status_card = self.dock_status_card();
        let computer = self.snapshot["workDock"]["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| !open && row["kind"] == "computer")
            .cloned()
            .unwrap_or_default();
        // "Can't reach <computer>", when it was last heard from and Retry take their own room, so the words beside the
        // counts go before the computer's name is cut.
        let status_width = if searching {
            // The field takes its room from the status, which keeps its mark.
            super::inbox_search::STATUS_WIDTH
        } else if computer.is_object() {
            let retry = if computer["busy"] == true { 0.0 } else { 56.0 };
            let seen = ghostex_i18n::tr_sent(&text(&computer, "age"));
            let seen = if computer["busy"] == true
                || seen.is_empty()
                || self.board.dock_width.get() <= super::computer_row::BAR_AGE_MIN_WIDTH
            {
                0.0
            } else {
                HEAD_GAP + dock_text_width(&seen, bar_font, p, cx)
            };
            24.0 + dock_text_width(
                &ghostex_i18n::tr_sent(&text(&computer, "title")),
                bar_font,
                p,
                cx,
            ) + retry
                + seen
                + 12.0
        } else {
            24.0 + dock_text_width("Worked for 59m 59s", bar_font, p, cx) + 12.0
        };
        let room = bar_width
            - 12.0
            - STRIP_PAD_X
            - HEAD_GAP
            - if collapsible { 24.0 + HEAD_GAP } else { 0.0 }
            - if has_menu {
                crate::app::window::page_band_geometry::CONTROL_SIZE + HEAD_GAP
            } else {
                0.0
            }
            - if fold_all.is_some() {
                22.0 + HEAD_GAP
            } else {
                0.0
            }
            - catch_up_width
            - (search_width + HEAD_GAP)
            - status_width;
        let chip_width = |number: String, word: Option<&str>| {
            HEAD_CHIP_PAD * 2.0
                + 13.0
                + 5.0
                + dock_text_width(&number, bar_font, p, cx)
                + word.map_or(0.0, |word| 4.0 + dock_text_width(word, bar_font, p, cx))
        };
        // What fits, tried in the order things drop: (words, Inbox word, In progress).
        let fits = |words: bool, inbox_word: bool, moving: bool| {
            let mut widths = vec![
                HEAD_CHIP_PAD * 2.0
                    + 14.0
                    + if inbox_word {
                        5.0 + dock_text_width(INBOX_NAME, bar_font, p, cx)
                    } else {
                        0.0
                    },
            ];
            let shown: Vec<&(&str, u64)> = counts
                .iter()
                .filter(|(group, _)| moving || *group != "moving")
                .collect();
            for (group, count) in &shown {
                widths.push(chip_width(
                    count.to_string(),
                    words.then(|| name_of(group, *count)),
                ));
            }
            widths.iter().sum::<f32>() + HEAD_GAP * widths.len().saturating_sub(1) as f32 <= room
        };
        let (named, show_inbox_text, show_moving) = [
            (true, true, true),
            (false, true, true),
            (false, false, true),
        ]
        .into_iter()
        .find(|(words, inbox_word, moving)| fits(*words, *inbox_word, *moving))
        .unwrap_or((false, false, false));
        let counts: Vec<(&'static str, u64)> = counts
            .into_iter()
            .filter(|(group, _)| show_moving || *group != "moving")
            .collect();
        let chip_hover_bg = p.foreground.opacity(if p.light { 0.075 } else { 0.105 });
        let chip_active_bg = p.foreground.opacity(if p.light { 0.13 } else { 0.16 });
        let chip_hover_border = p.foreground.opacity(0.10);
        let marks: Vec<AnyElement> = counts
            .into_iter()
            .map(|(group, count)| {
                let (icon, color) = if group == "review" {
                    ("titlebar/eye.svg", super::inbox_statuses::review_ink(p))
                } else {
                    let (icon, color) = super::coordinator_board::group_look(group);
                    (icon, color.map_or(p.muted, |color| gpui::rgb(color).into()))
                };
                let group_title = match group {
                    "needs" => ASKS_GROUP_NAME,
                    "blocked" => "Blocked",
                    "review" => "Review",
                    _ => "In progress",
                };
                // Blocked and Review show their rows in the Inbox itself (inbox_blocked.rs); the
                // other counts open the Work panel at their group.
                let in_inbox = matches!(group, "blocked" | "review");
                let tip = if in_inbox {
                    format!("Show {group_title} in {INBOX_NAME}")
                } else {
                    format!("Open {group_title} in Work")
                };
                let aria = tip.clone();
                let opens = board.is_object() || in_inbox;
                let is_hovered = self.board.dock_count_hovered == Some(group);
                let count_label = if named {
                    format!("{count} {}", name_of(group, count))
                } else {
                    count.to_string()
                };
                div()
                    .id(gpui::SharedString::from(format!("work-dock-count:{group}")))
                    .flex()
                    .items_center()
                    .gap(px(5.0 * s))
                    .px(px(HEAD_CHIP_PAD * s))
                    .py(px(2.0 * s))
                    .rounded(px(6.0 * s))
                    .border_1()
                    .border_color(if is_hovered && opens {
                        chip_hover_border
                    } else {
                        gpui::transparent_black()
                    })
                    .when(is_hovered && opens, |chip| chip.bg(chip_hover_bg))
                    .flex_shrink_0()
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                    })
                    .when(opens, |mark| {
                        mark.role(gpui::Role::Button)
                            .aria_label(aria)
                            .chat_cursor_pointer()
                            .active(move |style| {
                                style.bg(chip_active_bg).border_color(chip_hover_border)
                            })
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                let prev = this.board.dock_count_hovered;
                                if *hovered {
                                    this.board.dock_count_hovered = Some(group);
                                } else if this.board.dock_count_hovered == Some(group) {
                                    this.board.dock_count_hovered = None;
                                }
                                if this.board.dock_count_hovered != prev {
                                    this.notify_composer(cx);
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if group == "blocked" {
                                    this.open_inbox_at_blocked(window, cx);
                                    return;
                                }
                                if group == "review" {
                                    this.open_inbox_at_review(cx);
                                    return;
                                }
                                this.invoke(
                                    json!({"type": "showCoordinatorBoardGroup", "group": group}),
                                    cx,
                                );
                            }))
                    })
                    .child(
                        svg()
                            .path(icon)
                            .size(px(13.0 * s))
                            .flex_shrink_0()
                            .text_color(color),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0 * s))
                            .child(
                                div()
                                    .text_color(p.foreground)
                                    .font_features(gpui::FontFeatures(
                                        vec![("tnum".into(), 1)].into(),
                                    ))
                                    .child(count.to_string()),
                            )
                            .when(named, |wrap| {
                                wrap.child(
                                    div()
                                        .text_color(if is_hovered {
                                            p.foreground
                                        } else {
                                            p.card_muted
                                        })
                                        .child(name_of(group, count)),
                                )
                            }),
                    )
                    .when(false, |mark| mark.child(count_label))
                    .into_any_element()
            })
            .collect();
        let inbox_badge = div()
            .id("work-dock-inbox-label")
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .px(px(HEAD_CHIP_PAD * s))
            .flex_shrink_0()
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip(INBOX_FULL_NAME)
                    .keys(super::composer::hotkey_chord(Some("focusSessionInbox")))
                    .build(window, cx)
            })
            .child(
                svg()
                    .path("titlebar/inbox.svg")
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(p.foreground.opacity(0.85)),
            )
            .when(show_inbox_text, |badge| {
                badge.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.foreground)
                        .child(INBOX_NAME),
                )
            });
        let chip_hovered = self.board.dock_count_hovered.is_some();
        let mut head = div()
            .id("work-dock-head")
            .w_full()
            .flex_shrink_0()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(HEAD_GAP * s))
            .pl(px(12.0 * s))
            // CDXC:Coordinators 2026-11-25 DECISION:
            // User, of the Inbox label sitting almost on the bar's right edge, above the chat box
            // whose last pill (Boost) sits further in: "please make it shifted like the pill below
            // (have same space from the right edge)". The bar's last content ends as far from its
            // border as the pills strip's last pill does (`STRIP_PAD_X`). With the chevron button
            // (24px box, 14px glyph) its own 5px inset makes up the rest of that gap.
            .pr(px((STRIP_PAD_X
                - if collapsible {
                    (24.0 - 14.0) / 2.0
                } else {
                    0.0
                })
                * s))
            .text_size(px(bar_font * s))
            .line_height(px(19.0 * s))
            .whitespace_nowrap()
            .text_color(p.card_muted)
            .map(|head| {
                if open {
                    head.h(px(DOCK_BAR_HEIGHT * s + 1.0))
                        .border_b_1()
                        .border_color(p.composer_border)
                        .bg(p.foreground.opacity(super::pills_strip::STRIP_TINT))
                        .rounded_t(px(11.0 * s))
                } else {
                    head.h(px(DOCK_BAR_HEIGHT * s)).rounded(px(11.0 * s))
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(8.0 * s))
                    .overflow_hidden()
                    .map(|status| match status_card.as_ref() {
                        _ if computer.is_object() => {
                            status.child(self.computer_line_in_bar(&computer, p, cx))
                        }
                        Some(card) => status.child(self.working_line_in_bar(card, p, cx)),
                        // A working agent with no line to show yet: the bar never says Idle.
                        None if self.snapshot["workingCard"]["working"] == true => status,
                        None => status.child(super::working_card::idle_line_in_bar(p)),
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(HEAD_GAP * s))
                    .child(self.work_dock_search(searching, search_width, p, cx))
                    .child(inbox_badge)
                    .children(marks),
            )
            .when(catch_up.is_object(), |head| {
                head.child(self.work_dock_catch_up_button(&catch_up, HEAD_CHIP_PAD, p, cx))
            })
            .children(
                has_menu
                    .then(|| self.work_dock_header_menu(p, cx))
                    .flatten(),
            )
            .children(fold_all);
        if collapsible {
            head = head
                .role(gpui::Role::Button)
                .aria_label(if open {
                    "Collapse Inbox"
                } else {
                    "Expand Inbox"
                })
                .aria_expanded(open)
                .chat_cursor_pointer()
                .when(!chip_hovered, |head| {
                    head.hover(|style| style.bg(p.foreground.opacity(0.055)))
                })
                .child(
                    div()
                        .size(px(24.0 * s))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .rounded(px(6.0 * s))
                        .child(
                            svg()
                                .path("titlebar/chevron-down.svg")
                                .size(px(14.0 * s))
                                .flex_shrink_0()
                                .text_color(p.muted)
                                .with_transformation(gpui::Transformation::rotate(
                                    gpui::percentage(0.5 * (1.0 - turned.clamp(0.0, 1.0))),
                                )),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if in_panel {
                        this.bring_inbox_to_chat(cx);
                        return;
                    }
                    if open && folded_for_room {
                        // Back to the fold it was opened out of; it opens again by itself.
                        this.board.dock_peeked = false;
                        this.notify_composer(cx);
                        return;
                    }
                    if open {
                        this.close_inbox_search(cx);
                        this.set_optimistic_dock_hidden(true, cx);
                        return;
                    }
                    if folded_for_room {
                        this.board.dock_peeked = true;
                    }
                    if hidden_in_core {
                        this.set_optimistic_dock_hidden(false, cx);
                    } else {
                        this.notify_composer(cx);
                    }
                }));
        }
        head.into_any_element()
    }

    /// The Inbox header's ⋯: the round control the Work item pop-up and the page window wear
    /// (page_controls.rs `control_button`), with Mark everything as read (Clear Inbox until
    /// 2026-12-12, CDXC:Coordinators in gx-chat-core extras/work_cards/dock.rs) and its (i) hint
    /// saying what it marks and that questions stay (gx-chat-core `clear_inbox_hint`). It shows
    /// only while Clear Inbox does. Clear Inbox's Undo is the toast (`sync_inbox_undo_toast`).
    ///
    /// CDXC:Coordinators 2026-11-25 DECISION:
    /// User (Q4932): Archive all moves to a new ⋯ in the Inbox header; "pls name it correct so
    /// people understand wtf is archive and that it wont get rid of ones that are seen and it should
    /// have undo button also when i click this to undo all the ones archived pls". The item is
    /// "Clear Inbox", its line names what it marks. Since 2026-12-30 it no longer says that seen
    /// pages stay in Resources ("please remove this text here"), and per Q3955 ("put an 'i' next to
    /// the mark 'Everything as read' I hover to get the text, okay? I don't want the subtitle
    /// there") the hint sits behind the row's (i) hover card beside the menu instead of a subtitle.
    pub(super) fn work_dock_header_menu(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let clear = self.snapshot["workDock"]["clearInbox"].clone();
        if !clear.is_object() {
            return None;
        }
        // Catch up is the bar's own ▶ (Q1146 A), so it is not repeated here.
        let mut rows = Vec::new();
        if clear.is_object() {
            rows.push(json!({
                "label": text(&clear, "label"),
                "info": text(&clear, "hint"),
                "infoCard": "beside",
                "iconPath": "titlebar/checks.svg",
                "command": clear["command"],
            }));
        }
        Some(super::inbox_pings::dock_header_more_button(
            "work-dock-head-more",
            "More Inbox actions",
            rows,
            200.0,
            p,
            cx,
        ))
    }

    /// Raises the app's toast with Undo (window/toast.rs `GpuiAppToastAction::ChatUndo`) once for
    /// each new press that can be taken back (gx-chat-core `workDock.undoToast`: an answer, one row's
    /// Seen or Dismiss, a whole section), for as long as the core keeps the undo. The host finds this view by its session and makes the
    /// toast's Undo run the core's command here, so it restores exactly what that press hid and
    /// takes back the note for the agent.
    ///
    /// CDXC:Coordinators 2026-11-25 DECISION:
    /// User (Q4931): undo with a toast; of the full-width "Archived N · Undo" row: "i dont want to
    /// see that undo item when i archive something please it's too big ... the placement of that
    /// undo list item is bad too". The row is gone; a small toast just above the Inbox (CDXC:AppModal
    /// 2026-12-22 in window/toast/placement.rs) says what was marked, with Undo, for a few seconds.
    pub(in crate::app::native_chat) fn sync_inbox_undo_toast(
        &self,
        before: &Value,
        cx: &mut Context<Self>,
    ) {
        let undo = &self.snapshot["workDock"]["undoToast"];
        let id = &undo["id"];
        if !undo.is_object() || id.is_null() || *id == before["workDock"]["undoToast"]["id"] {
            return;
        }
        let shown_ms = undo["remainingMs"].as_u64().unwrap_or(0);
        if shown_ms < 500 {
            return;
        }
        cx.emit(super::state::NativeChatEvent::Host(json!({
            "type": "toast",
            // One id: the core keeps one undo, so a newer press's toast takes the older's place.
            "toastId": "inbox-undo",
            "level": "success",
            "title": text(undo, "label"),
            "description": text(undo, "detail"),
            "durationMs": shown_ms,
            "chatUndo": undo["command"],
        })));
    }
}

/// The Inbox's main Catch up; what finished has one of its own on its header.
pub(super) fn catch_up_button(dock: &Value) -> Value {
    dock["catchUpParts"]["main"].clone()
}

/// The end of an Inbox group header: its `buttons` (Mark all as read, the ⋯), then the chevron in
/// its box, 2px apart as on the Inbox bar (`DOCK_CHEVRON`).
pub(in crate::app::native_chat) fn dock_header_end(
    buttons: Vec<gpui::AnyElement>,
    turn: f32,
    p: &ChatAppearance,
) -> gpui::AnyElement {
    let s = p.scale;
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(HEAD_GAP * s))
        .children(buttons)
        .child(
            div()
                .size(px(DOCK_CHEVRON_BOX * s))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(
                    super::disclosure_motion::turned_chevron(turn, false)
                        .size(px(DOCK_CHEVRON * s))
                        .text_color(p.card_muted),
                ),
        )
        .into_any_element()
}
