//! The Inbox's Statuses section (gx-chat-core `extras::inbox_statuses`, the dock's `statuses`):
//! the Live pages that ask nothing and the to-do style statuses, under the asks, each with a gray
//! mark (a page, or a to-do's checkbox), its title, the thread that sent it and when. Its header
//! folds it; a page's row opens its page, which moves it to Recent, and a to-do style one opens the
//! to-do's floating card (dock_ask_modal.rs) with Seen in place of Done; under the pointer a row's
//! time gives way to its Seen check; "N more" shows the rest in place; Mark all read (under the
//! header's ⋯) clears them all with the Inbox's Undo toast. No right-click menu. The GPUI web build compiles this file too.
//! Review (gx-chat-core `extras::inbox_review`) is the first of these sections: its rows say why
//! they are there in a pill and carry one button, Open and then Approve (`dock_review_row`).
//!
//! CDXC:Coordinators 2026-12-06 SEE-ALSO: the user's decision lives in
//! packages/gx-chat-core/src/extras/inbox_statuses.rs; the phone draws the same section
//! (apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx).

use super::work_cards::{
    DOCK_GAP, DOCK_ROW_PAD_X, dock_group_label, dock_group_line, dock_rows_width, dock_text_cut,
    dock_text_width, dock_trail_button,
};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::Value;

/// The section's fold, as the chat's disclosure motion knows it (`dock_fold`).
const STATUSES_MOTION: &str = "work-dock:statuses";
/// A status's page mark, gray where an ask's is pink.
pub(super) const STATUS_ICON: &str = "titlebar/file.svg";
/// A to-do style status's mark: the to-do's checkbox, gray.
pub(super) const NOTE_ICON: &str = "titlebar/checkbox.svg";
/// A suggestion's mark by its type (gx-protocol suggestion_types.rs `icon`), gray; one without a
/// type has the bulb.
pub(crate) fn suggestion_icon(row: &Value) -> &'static str {
    match row["suggestionType"]["icon"].as_str() {
        Some("clock") => "titlebar/clock.svg",
        Some("bug") => "titlebar/bug.svg",
        Some("alert-triangle") => "titlebar/alert-triangle.svg",
        Some("bolt") => "titlebar/bolt.svg",
        Some("eraser") => "titlebar/eraser.svg",
        _ => "titlebar/bulb.svg",
    }
}

/// The word in front of a suggestion's title ("Save time"), in the app's language.
pub(crate) fn suggestion_word(row: &Value) -> String {
    let word = row["suggestionType"]["word"].as_str().unwrap_or_default();
    ghostex_i18n::tr(word).to_string()
}

/// One kind's section of Statuses (gx-chat-core `inbox_statuses::KINDS`): its fold's motion key,
/// its optimistic fold's name, its element id and its header's mark. `None` is the one Statuses
/// section a core from before the split sends.
#[derive(Clone, Copy)]
struct StatusesKind {
    id: Option<&'static str>,
    motion: &'static str,
    section: &'static str,
    element: &'static str,
    more: &'static str,
    mark: &'static str,
    /// The count's and its rows' marks' colour.
    ink: StatusesInk,
}

/// Review's blue, Finished's green, else gray.
#[derive(Clone, Copy, PartialEq)]
enum StatusesInk {
    Review,
    Finished,
    Quiet,
}

fn statuses_kind(id: &str) -> StatusesKind {
    match id {
        "review" => StatusesKind {
            id: Some("review"),
            motion: "work-dock:statuses:review",
            section: "statuses:review",
            element: "work-dock-statuses-review",
            more: "work-dock-statuses-review-more",
            mark: "work-dock-statuses-review-approve-all",
            ink: StatusesInk::Review,
        },
        "suggestions" => StatusesKind {
            id: Some("suggestions"),
            motion: "work-dock:statuses:suggestions",
            section: "statuses:suggestions",
            element: "work-dock-statuses-suggestions",
            more: "work-dock-statuses-suggestions-more",
            mark: "work-dock-statuses-suggestions-mark-read",
            ink: StatusesInk::Quiet,
        },
        "finished" => StatusesKind {
            id: Some("finished"),
            motion: "work-dock:statuses:finished",
            section: "statuses:finished",
            element: "work-dock-statuses-finished",
            more: "work-dock-statuses-finished-more",
            mark: "work-dock-statuses-finished-mark-read",
            ink: StatusesInk::Finished,
        },
        _ => StatusesKind {
            id: None,
            motion: STATUSES_MOTION,
            section: "statuses",
            element: "work-dock-statuses",
            more: "work-dock-statuses-more",
            mark: "work-dock-statuses-mark-read",
            ink: StatusesInk::Quiet,
        },
    }
}

/// A status row's mark and colour, shared by its Inbox row and its opened card so the two always
/// match: a to-do style status the to-do's checkbox (a suggestion its type's icon), a page the file, in
/// Finished's green when the row sits under Finished, else gray.
///
/// CDXC:Coordinators 2026-12-15 DECISION:
/// User, of an opened Finished card whose mark was gray: "should be green like the inbox item so
/// i can associate it's the same one". The row and the card take their mark from here.
pub(super) fn status_row_mark(
    row: &Value,
    in_finished: bool,
    p: &ChatAppearance,
) -> (&'static str, gpui::Hsla) {
    if row["review"].is_object() {
        return (review_icon(&row["review"]), review_ink(p));
    }
    let icon = if row["note"] == true {
        if text(row, "noteKind") == "suggestion" {
            suggestion_icon(row)
        } else {
            NOTE_ICON
        }
    } else {
        STATUS_ICON
    };
    // User: "color icons under finished with green pls": Finished's rows take its count's green.
    let color = if in_finished {
        super::work_cards::status_look("finished", p).1
    } else {
        p.card_muted
    };
    (icon, color)
}

/// Review's blue, on its count, its rows' marks and the closed bar's eye. The phone's is the same
/// pair (InboxStatuses.tsx `reviewColor`).
pub(super) fn review_ink(p: &ChatAppearance) -> gpui::Hsla {
    review_blue(p.light).into()
}

/// The same blue for the all-projects Inbox (native_inbox/rows.rs), which has no chat colours.
pub(crate) fn review_blue(light: bool) -> gpui::Rgba {
    gpui::rgb(if light { 0x2563eb } else { 0x60a5fa })
}

/// Why a row waits in Review, as its mark; `review` is gx-chat-core's `inbox_review::mark`.
pub(crate) fn review_icon(review: &Value) -> &'static str {
    match review["icon"].as_str() {
        Some("git-pull-request") => "titlebar/git-pull-request.svg",
        Some("photo") => "titlebar/photo.svg",
        Some("file-text") => "titlebar/file-text.svg",
        _ => "titlebar/eye.svg",
    }
}

/// Whether a status row sits under Finished (gx-chat-core `inbox_statuses::kind_of`).
pub(super) fn status_row_in_finished(row: &Value) -> bool {
    !(row["note"] == true && text(row, "noteKind") == "suggestion")
}

impl NativeChatView {
    /// The open Inbox's All caught up line once no ping and no status is left (gx-chat-core
    /// `inbox_fold::caught_up`, Q1941 A): a check and the label, quiet, as tall as a row. The
    /// phone draws the same line (WorkCards.tsx).
    pub(super) fn work_dock_caught_up(&self, value: &Value, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        div()
            .id("work-dock-caught-up")
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(6.0 * s))
            .text_color(p.muted)
            .child(
                svg()
                    .path("titlebar/check.svg")
                    .size(px(13.0 * s))
                    .flex_none()
                    .text_color(p.muted),
            )
            .child(div().min_w_0().truncate().child(text(value, "label")))
            .into_any_element()
    }

    /// Statuses split by kind (Suggestions and Finished; the user's W243 and W261 decisions in
    /// gx-chat-core `inbox_statuses::KINDS`), each its own section; a core from before the split
    /// sends one. `value` is the dock's `statuses` with its rows held (inbox_hold.rs), so each
    /// kind takes its rows from it, in their held order.
    pub(super) fn work_dock_status_sections(
        &self,
        value: &Value,
        above: bool,
        open_above: &mut bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<Vec<AnyElement>> {
        let sections = value["sections"].as_array().cloned().unwrap_or_default();
        if sections.is_empty() {
            return vec![self.work_dock_statuses(value, "", above, open_above, p, cx)];
        }
        let mut above = above;
        let mut out = Vec::new();
        for mut section in sections {
            let id = text(&section, "id");
            section["rows"] = Value::Array(
                value["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|row| text(row, "section") == id)
                    .cloned()
                    .collect(),
            );
            ghostex_gx_chat_core::extras::inbox_hold::only_drawn(&mut section);
            out.push(self.work_dock_statuses(&section, &id, above, open_above, p, cx));
            above = true;
        }
        out
    }

    /// A Statuses header and, unfolded, its rows and "N more". With rows `above` it, the groups'
    /// hairline runs along its top edge while it is open or moving.
    fn work_dock_statuses(
        &self,
        value: &Value,
        kind: &str,
        above: bool,
        open_above: &mut bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let kind = statuses_kind(kind);
        let core_open = value["folded"] != true;
        let open = self.effective_dock_section_open(kind.section, core_open);
        let (motion, turn) = self.dock_fold(kind.motion, open, cx);
        let line_above = above && (open || motion.is_some() || *open_above);
        *open_above = open || motion.is_some();
        let mark_all = &value["markAllRead"]["command"];
        let header = div()
            .id(kind.element)
            .group(kind.element)
            .role(gpui::Role::Button)
            .aria_label(format!(
                "{}, {}",
                text(value, "label"),
                text(value, "countLabel")
            ))
            .aria_expanded(open)
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .pl(px(DOCK_ROW_PAD_X * s))
            .pr(px(super::work_cards::DOCK_HEADER_PAD_R * s))
            .py(px(6.0 * s))
            .rounded(px(8.0 * s))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.foreground.opacity(0.04))
                    .text_color(p.foreground)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .child(dock_group_label(&text(value, "label"), p))
                    .child(crate::app::element::count_badge(
                        value["count"].as_u64().unwrap_or(0).to_string(),
                        match kind.ink {
                            StatusesInk::Review => review_ink(p),
                            StatusesInk::Finished => {
                                super::work_cards::status_look("finished", p).1
                            }
                            StatusesInk::Quiet => p.foreground,
                        },
                        s,
                    )),
            )
            // What clears or approves the section, folded or not (`dock_header_all`).
            .child(super::work_cards::dock_header_end(
                if mark_all.is_object() || value["snoozeAll"].is_object() {
                    let button = super::inbox_pings::dock_header_all(
                        kind.mark,
                        match kind.ink {
                            StatusesInk::Finished => None,
                            StatusesInk::Review => Some("titlebar/checks.svg"),
                            StatusesInk::Quiet => Some("titlebar/x.svg"),
                        },
                        &value["snoozeAll"],
                        &value["queueAll"],
                        &value["markAllRead"],
                        p,
                        cx,
                    );
                    // CDXC:Coordinators 2026-12-26 DECISION: User (W1063), "Buttons, order and the second Catch up" are "the same everywhere": what finished also has its own Catch up here.
                    let finished = &self.snapshot["workDock"]["catchUpParts"]["finished"];
                    let catch_up = (kind.ink == StatusesInk::Finished && finished.is_object())
                        .then(|| self.finished_catch_up_button(finished, p, cx));
                    let snooze = super::inbox_pings::dock_header_snooze_button(
                        format!("{}-snooze", kind.element),
                        &value["snoozeAll"],
                        p,
                        cx,
                    );
                    let buttons = catch_up.into_iter().chain(snooze).chain([button]).collect();
                    super::row_rest::header_buttons(
                        buttons,
                        kind.element.into(),
                        self.header_menu_open(kind.element),
                        p,
                    )
                } else {
                    Vec::new()
                },
                turn,
                p,
            ))
            .when(line_above, |header| {
                header.child(dock_group_line(p))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let next_open = this.toggle_optimistic_dock_section(kind.section, core_open, cx);
                let mut command = serde_json::json!({ "type": "inboxStatuses", "op": if next_open { "unfold" } else { "fold" } });
                if let Some(id) = kind.id {
                    command["section"] = serde_json::json!(id);
                }
                this.invoke(command, cx);
            }));
        let mut out = vec![header.into_any_element()];
        if open || motion.is_some() {
            let mut body = div().w_full().min_w_0().flex().flex_col();
            let shown = value["shown"]
                .as_u64()
                .map_or(usize::MAX, |shown| shown as usize);
            for (index, row) in value["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .take(shown)
                .enumerate()
            {
                body = body.child(if row["review"].is_object() {
                    self.dock_review_row(row, index, p, cx)
                } else {
                    self.dock_status_row(row, index, kind.ink == StatusesInk::Finished, p, cx)
                });
            }
            if value["more"].is_object() {
                let more = value["more"]["command"].clone();
                body = body.child(
                    div()
                        .w_full()
                        .px(px(DOCK_ROW_PAD_X * s))
                        .pt(px(4.0 * s))
                        .pb(px(5.0 * s))
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("{}-rows", kind.more)))
                                .role(gpui::Role::Button)
                                .pl(px(23.0 * s))
                                .text_color(p.muted)
                                .chat_cursor_pointer()
                                .hover(|style| style.text_color(p.foreground))
                                .aria_expanded(value["more"]["expanded"] == true)
                                .child(text(&value["more"], "label"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.free_inbox_height();
                                    this.invoke(more.clone(), cx);
                                })),
                        ),
                );
            }
            out.push(self.disclosure_body_motion(
                kind.motion,
                motion,
                0.0,
                body.into_any_element(),
            ));
        }
        out
    }

    /// One status: the gray mark, its title and when. A click opens the
    /// page (which moves it to Recent), or a to-do style status's floating card; under the pointer
    /// the time gives way to the Seen check. A suggestion has Queue it and Dismiss instead.
    fn dock_status_row(
        &self,
        row: &Value,
        index: usize,
        green_icon: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(row, "key");
        let note = row["note"] == true;
        let open = row["open"].clone();
        let seen = row["seen"].clone();
        let seen_label = Some(text(row, "seenLabel"))
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| "Seen".to_string());
        // A suggestion's word takes the thread's room; its card names the thread.
        let suggestion = text(row, "noteKind") == "suggestion";
        let thread = if suggestion {
            String::new()
        } else {
            text(row, "thread")
        };
        let word = suggestion_word(row);
        let sent = text(row, "age");
        let sent_title = text(row, "sentTitle");
        // One line; a cut title shows its whole text on hover (CDXC:Coordinators 2026-12-09 in
        // work_cards/sizes.rs `dock_text_cut`).
        //
        // CDXC:Coordinators 2026-12-24 DECISION:
        // User, of a Finished row whose long title sat alone under its icon and age: "wtf is this wrapping here please fix this so it's like all the others in the inbox it's very bad". Every status and Review row keeps to one line at any width: the title is cut, and the age or the buttons stay at the right. The thread's name is in the title's tooltip and on the card (CDXC:Inbox 2026-12-27). Supersedes the 2026-12-21 row that put a title too long for its line on a second one, and Review's in a narrow chat.
        let title = text(row, "title");
        let end_room = DOCK_GAP + dock_trail_button().max(dock_text_width(&sent, 14.0, p, cx));
        let word_room = if word.is_empty() {
            0.0
        } else {
            dock_text_width(&word, 14.0, p, cx) + DOCK_GAP
        };
        let whole =
            dock_rows_width(self) - 2.0 * DOCK_ROW_PAD_X - 13.0 - DOCK_GAP - end_room - word_room;
        // A suggestion's Queue it and Dismiss stand in its time's place, which then has no Seen check to
        // give way to (suggestion_queue.rs).
        // They show under the pointer (CDXC:Inbox 2026-12-27 in gx-chat-core extras/row_asks.rs).
        let rest_name = format!("status:{key}");
        let at_rest = !self.row_pointed_at(&rest_name);
        let own = (!at_rest)
            .then(|| self.row_suggestion_buttons(row, &seen, whole, p, cx))
            .flatten();
        let (buttons_room, buttons) = match own {
            Some((room, buttons)) => (room + DOCK_GAP - end_room, Some(buttons)),
            None => (0.0, None),
        };
        let seen = if buttons.is_some() { Value::Null } else { seen };
        let (sender_room, sender) = if at_rest {
            (0.0, None)
        } else {
            self.status_row_sender(&key, row, whole - buttons_room, p, cx)
        };
        let title_room = whole - buttons_room - sender_room;
        // The whole title when it is cut, and always the thread that sent it.
        let title_tip = if !thread.is_empty() {
            Some(format!("{title} \u{b7} {thread}"))
        } else {
            dock_text_cut(&title, 14.0, gpui::FontWeight::NORMAL, title_room, p, cx)
                .then(|| title.clone())
        };
        let hover = gpui::SharedString::from(format!("dock-status-hover:{key}"));
        // The time, and over it the Seen check that takes its place under the pointer, the way a
        // pinged row's ⋯ takes its age's (work_cards/row_parts.rs `row_age_menu`).
        let end = div()
            .relative()
            .flex_shrink_0()
            .min_w(px(dock_trail_button() * s))
            .flex()
            .items_center()
            .justify_end()
            .when(!sent.is_empty(), |slot| {
                slot.child(
                    div()
                        .id(gpui::SharedString::from(format!("dock-status-sent:{key}")))
                        .text_color(p.muted)
                        .font_features(gpui::FontFeatures(vec![("tnum".into(), 1)].into()))
                        .when(seen.is_object(), |stamp| {
                            stamp.group_hover(hover.clone(), |style| style.opacity(0.0))
                        })
                        .child(sent)
                        .when(!sent_title.is_empty(), |stamp| {
                            stamp.tooltip(move |window, cx| {
                                crate::app::screenshot_mode::tooltip(sent_title.clone())
                                    .build(window, cx)
                            })
                        }),
                )
            })
            .when(seen.is_object(), |slot| {
                slot.child(
                    div()
                        .id(gpui::SharedString::from(format!("dock-status-seen:{key}")))
                        .role(gpui::Role::Button)
                        .aria_label(seen_label.clone())
                        .absolute()
                        .right_0()
                        .top(gpui::relative(0.5))
                        .mt(px(-dock_trail_button() / 2.0 * s))
                        .size(px(dock_trail_button() * s))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0 * s))
                        .opacity(0.0)
                        .group_hover(hover.clone(), |style| style.opacity(1.0))
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.08)))
                        .tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(seen_label.clone())
                                .build(window, cx)
                        })
                        .child(
                            svg()
                                .path(if suggestion {
                                    super::suggestion_queue::DISMISS_ICON
                                } else {
                                    "titlebar/check.svg"
                                })
                                .size(px(14.0 * s))
                                .text_color(p.card_muted),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(seen.clone(), cx);
                        })),
                )
            });
        let modal_key = key.clone();
        let mark = {
            let (icon, color) = status_row_mark(row, green_icon, p);
            svg()
                .path(icon)
                .flex_shrink_0()
                .size(px(13.0 * s))
                .text_color(color)
        };
        let label = div()
            .id(gpui::SharedString::from(format!("dock-status-title:{key}")))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(p.foreground)
            .child(title)
            .when_some(title_tip, |line, tip| {
                line.tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
            });
        let context_rows = Self::row_menu(row);
        div()
            .id(gpui::SharedString::from(format!(
                "dock-status:{key}:{index}"
            )))
            .group(hover.clone())
            .on_hover(Self::point_at_row(rest_name, cx))
            .role(gpui::Role::Button)
            .aria_label(if word.is_empty() {
                text(row, "title")
            } else {
                format!("{word}: {}", text(row, "title"))
            })
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(6.0 * s))
            .rounded(px(8.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.04)))
            .when(!context_rows.is_empty(), |el| {
                el.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.show_dock_row_menu(context_rows.clone(), event.position, window, cx);
                    }),
                )
            })
            .child(mark)
            .when(!word.is_empty(), |line| {
                line.child(div().flex_shrink_0().text_color(p.muted).child(word))
            })
            .child(label)
            .children(sender)
            // They take the time's place, as the Seen check does.
            .when(buttons.is_none(), |line| line.child(end))
            .children(buttons)
            .on_click(cx.listener(move |this, _, window, cx| {
                if note {
                    this.open_dock_ask_modal(&modal_key, window, cx);
                } else {
                    this.open_work_target(open.clone(), window, cx);
                }
            }))
            .into_any_element()
    }

    /// Who sent a finished item, a suggestion or a review, and the room it takes of `room`: by name
    /// while the title keeps half of it, else the logo alone.
    fn status_row_sender(
        &self,
        key: &str,
        row: &Value,
        room: f32,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> (f32, Option<AnyElement>) {
        if !super::item_sender::has_sender(row) {
            return (0.0, None);
        }
        let width = |named| super::item_sender::sender_width(row, named, p, cx) + DOCK_GAP;
        let named = width(true) <= room / 2.0;
        (width(named), self.row_sender(key, row, named, p, cx))
    }

    /// Opens a Review row the way its button or a press on it does, and tells the core it was
    /// opened: it stays in Review, dimmed, until its button (Approve by then) is pressed.
    fn open_review_row(
        &mut self,
        row: &Value,
        command: Value,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if command.is_object() {
            self.open_work_target(command, window, cx);
        } else {
            self.open_dock_ask_modal(&text(row, "key"), window, cx);
        }
        if row["review"]["onOpen"].is_object() {
            self.invoke(row["review"]["onOpen"].clone(), cx);
        }
    }

    /// One item to review: its blue mark, its title, "Not merged" on work that isn't, its one button
    /// (Open, then Approve once opened) and when it came. A press on the row opens it; its ⋯ on hover and a
    /// right-click have its actions (`row_menu`).
    fn dock_review_row(
        &self,
        row: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const PILL_PAD: f32 = 8.0;
        const BUTTON_PAD: f32 = 26.0;
        const LEAST_TITLE: f32 = 120.0;
        let s = p.scale;
        let key = text(row, "key");
        let review = &row["review"];
        let title = text(row, "title");
        let pill = text(review, "pill");
        let button = text(&review["button"], "label");
        let sent = text(row, "age");
        let opened = review["opened"] == true;
        let medium = gpui::FontWeight::NORMAL;
        // At rest only what it asks (CDXC:Inbox 2026-12-27 in gx-chat-core extras/row_asks.rs).
        let menu_key = format!("review:{key}");
        let at_rest = !self.row_pointed_at(&menu_key) && !self.dock_row_menu_open(&menu_key);
        let word = super::row_rest::rest_word(row, sent.clone());
        let end_room = if at_rest {
            dock_text_width(&word, 14.0, p, cx) + DOCK_GAP
        } else {
            dock_text_width(&button, 14.0, p, cx)
                + BUTTON_PAD
                + dock_text_width(&sent, 14.0, p, cx).max(dock_trail_button())
                + 2.0 * DOCK_GAP
        };
        let whole = dock_rows_width(self) - 2.0 * DOCK_ROW_PAD_X - 13.0 - DOCK_GAP - end_room;
        let pill_room = dock_text_width(&pill, 12.0, p, cx) + 2.0 * PILL_PAD + DOCK_GAP;
        // In a narrow chat the pill gives its room to the title; the item's card says the rest.
        let pill_shown = !at_rest && !pill.is_empty() && whole - pill_room >= LEAST_TITLE;
        let title_room = if pill_shown { whole - pill_room } else { whole };
        let (sender_room, sender) = if at_rest {
            (0.0, None)
        } else {
            self.status_row_sender(&key, row, title_room, p, cx)
        };
        let title_room = title_room - sender_room;
        let title_cut = dock_text_cut(&title, 14.0, medium, title_room, p, cx);
        let label = div()
            .id(gpui::SharedString::from(format!("dock-review-title:{key}")))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(if opened { p.muted } else { p.foreground })
            .child(title.clone())
            .when(title_cut, |line| {
                let title = title.clone();
                line.tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(title.clone()).build(window, cx)
                })
            });
        let (icon, color) = status_row_mark(row, false, p);
        let mark = svg()
            .path(icon)
            .flex_shrink_0()
            .size(px(13.0 * s))
            .text_color(color)
            .when(opened, |mark| mark.opacity(0.55));
        let why = pill_shown.then(|| {
            div()
                .flex_shrink_0()
                .px(px(PILL_PAD * s))
                .rounded_full()
                .bg(p.foreground.opacity(0.07))
                .text_size(px(12.0 * s))
                .line_height(px(19.0 * s))
                .text_color(p.card_muted)
                .child(pill)
        });
        let act = {
            let row = row.clone();
            self.tone_button(
                gpui::SharedString::from(format!("dock-review-button:{key}")),
                &button,
                None,
                super::tone_card::ToneButton::Secondary,
                None,
                false,
                p,
            )
            .aria_label(format!("{button}: {title}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let review = &row["review"];
                let command = review["button"]["command"].clone();
                if review["opens"] == true {
                    this.open_review_row(&row, command, window, cx);
                } else {
                    this.invoke(command, cx);
                }
            }))
        };
        // When it came, and over it on hover the ⋯ with the row's actions, as on a ping.
        let hover = gpui::SharedString::from(format!("dock-review-hover:{key}"));
        let stamp = self.row_age_menu(&menu_key, &sent, &hover, row, p, cx);
        let menu = Self::row_menu(row);
        let line = div()
            .id(gpui::SharedString::from(format!(
                "dock-review:{key}:{index}"
            )))
            .group(hover)
            .on_hover(Self::point_at_row(menu_key, cx))
            .role(gpui::Role::Button)
            .aria_label(title)
            .w_full()
            .min_w_0()
            .flex()
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(3.0 * s))
            .rounded(px(8.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.04)))
            .when(!menu.is_empty(), |el| {
                el.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.show_dock_row_menu(menu.clone(), event.position, window, cx);
                    }),
                )
            });
        let line = line
            .items_center()
            .gap(px(DOCK_GAP * s))
            .child(mark)
            .child(label)
            .children(why)
            .children(sender)
            .when(!at_rest, |line| line.child(act).child(stamp))
            .when(at_rest, |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        // As tall as with its button, so the row keeps its height.
                        .h(px(dock_trail_button() * s))
                        .flex()
                        .items_center()
                        .text_color(p.muted)
                        .child(word),
                )
            });
        let row = row.clone();
        line.on_click(cx.listener(move |this, _, window, cx| {
            // A page opens as a page; the rest shows its card, which says what to check.
            let command = if row["note"] == true {
                Value::Null
            } else {
                row["open"].clone()
            };
            this.open_review_row(&row, command, window, cx);
        }))
        .into_any_element()
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod row_tests {
    use super::*;
    use crate::app::native_chat::state::NativeChatConfig;
    use gpui::{AppContext as _, Entity, Render, TestAppContext, Window};
    use serde_json::json;

    /// Draws one row as the Inbox does, `width` wide.
    struct Probe {
        chat: Entity<NativeChatView>,
        row: Value,
        width: f32,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (row, width) = (self.row.clone(), self.width);
            let line = self.chat.update(cx, |chat, cx| {
                chat.board.dock_width.set(width);
                let p = ChatAppearance::current(&Value::Null);
                if row["review"].is_object() {
                    chat.dock_review_row(&row, 0, &p, cx)
                } else {
                    chat.dock_status_row(&row, 0, true, &p, cx)
                }
            });
            div()
                .w(px(width))
                .child(div().debug_selector(|| "row".into()).child(line))
        }
    }

    fn row_height(
        title: &str,
        thread: &str,
        review: bool,
        width: f32,
        cx: &mut TestAppContext,
    ) -> f32 {
        let mut row = json!({ "key": "status:1", "title": title, "thread": thread, "age": "7h",
            "note": true, "seen": { "type": "seen" } });
        if review {
            row["review"] = json!({ "pill": "Pull request", "button": { "label": "Approve" } });
        }
        let (_, cx) = cx.add_window_view(|_, cx| Probe {
            chat: cx.new(|cx| {
                NativeChatView::new(
                    NativeChatConfig {
                        machine_id: "local".into(),
                        project_id: String::new(),
                        // No session: nothing is started for it.
                        session_id: String::new(),
                        sidebar_session_id: String::new(),
                        shell_session_id: crate::TerminalSessionId(0),
                        client_id: "row-test".into(),
                        remote: None,
                        app: None,
                        parent_native_view: std::ptr::null_mut(),
                        initial_snapshot: None,
                        initial_presentation: None,
                        in_flow: false,
                        page_box: None,
                    },
                    cx,
                )
            }),
            row,
            width,
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        f32::from(cx.debug_bounds("row").expect("the row").size.height)
    }

    #[gpui::test]
    fn a_very_long_title_keeps_its_row_on_one_line(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let long =
            "Rebuild every computer in the shop on the latest version of the till ".repeat(6);
        for review in [false, true] {
            let short = row_height("Ready", "", review, 736.0, cx);
            for width in [320.0, 480.0, 736.0, 1200.0] {
                for thread in ["", "Till: update every computer in the shop"] {
                    assert_eq!(
                        row_height(&long, thread, review, width, cx),
                        short,
                        "review {review}, {width} wide, thread {thread:?}"
                    );
                }
            }
        }
    }
}
