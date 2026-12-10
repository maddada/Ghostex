//! The Inbox's Statuses section (gx-chat-core `extras::inbox_statuses`, the dock's `statuses`):
//! the Live pages that ask nothing and the to-do style statuses, under the asks, each with a gray
//! mark (a page, or a to-do's checkbox), its title, the thread that sent it and when. Its header
//! folds it; a page's row opens its page, which moves it to Recent, and a to-do style one opens the
//! to-do's floating card (dock_ask_modal.rs) with Seen in place of Done; under the pointer a row's
//! time gives way to its Seen check; "N more" shows the rest in place; Mark all read (under the
//! header's ⋯) clears them all with the Inbox's Undo toast. No right-click menu. The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-06 SEE-ALSO: the user's decision lives in
//! packages/gx-chat-core/src/extras/inbox_statuses.rs; the phone draws the same section
//! (apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx).

use super::work_cards::{
    DOCK_CHEVRON, DOCK_GAP, DOCK_ROW_PAD_X, DOCK_TRAIL_BUTTON, DOCK_TRAIL_BUTTON_RIGHT,
    dock_group_label, dock_group_line, dock_rows_width, dock_text_cut, dock_text_width,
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
/// A coordinator suggestion status's mark, gray.
const SUGGESTION_ICON: &str = "titlebar/bulb.svg";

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
    icon: &'static str,
}

fn statuses_kind(id: &str) -> StatusesKind {
    match id {
        "suggestions" => StatusesKind {
            id: Some("suggestions"),
            motion: "work-dock:statuses:suggestions",
            section: "statuses:suggestions",
            element: "work-dock-statuses-suggestions",
            more: "work-dock-statuses-suggestions-more",
            icon: SUGGESTION_ICON,
        },
        "done" => StatusesKind {
            id: Some("done"),
            motion: "work-dock:statuses:done",
            section: "statuses:done",
            element: "work-dock-statuses-done",
            more: "work-dock-statuses-done-more",
            icon: NOTE_ICON,
        },
        "reports" => StatusesKind {
            id: Some("reports"),
            motion: "work-dock:statuses:reports",
            section: "statuses:reports",
            element: "work-dock-statuses-reports",
            more: "work-dock-statuses-reports-more",
            icon: STATUS_ICON,
        },
        _ => StatusesKind {
            id: None,
            motion: STATUSES_MOTION,
            section: "statuses",
            element: "work-dock-statuses",
            more: "work-dock-statuses-more",
            icon: STATUS_ICON,
        },
    }
}

impl NativeChatView {
    /// Statuses split by kind (Suggestions, Done, Reports; the user's W243 decision in
    /// gx-chat-core `inbox_statuses::KINDS`), each its own section; a core from before the split
    /// sends one. `value` is the dock's `statuses` with its rows held (inbox_hold.rs), so each
    /// kind takes its rows from it, in their held order.
    pub(super) fn work_dock_status_sections(
        &self,
        value: &Value,
        above: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<Vec<AnyElement>> {
        let sections = value["sections"].as_array().cloned().unwrap_or_default();
        if sections.is_empty() {
            return vec![self.work_dock_statuses(value, "", above, p, cx)];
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
            out.push(self.work_dock_statuses(&section, &id, above, p, cx));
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
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let kind = statuses_kind(kind);
        let core_open = value["folded"] != true;
        let open = self.effective_dock_section_open(kind.section, core_open);
        let (motion, turn) = self.dock_fold(kind.motion, open, cx);
        let mark_all = value["markAllRead"]["command"].clone();
        let mark_all_label = text(&value["markAllRead"], "label");
        let header = div()
            .id(kind.element)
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
            .px(px(DOCK_ROW_PAD_X * s))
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
                svg()
                    .path(kind.icon)
                    .flex_shrink_0()
                    .size(px(13.0 * s))
                    .text_color(p.card_muted),
            )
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
                        p.foreground,
                        s,
                    )),
            )
            .when(open && mark_all.is_object(), |header| {
                header.child(super::inbox_pings::dock_header_more_button(
                    kind.more,
                    "More status actions",
                    vec![serde_json::json!({
                        "label": mark_all_label,
                        "iconPath": "titlebar/check.svg",
                        "command": mark_all,
                    })],
                    200.0,
                    p,
                    cx,
                ))
            })
            .child(
                super::disclosure_motion::turned_chevron(turn, false)
                    .flex_shrink_0()
                    .size(px(DOCK_CHEVRON * s))
                    .text_color(p.card_muted),
            )
            .when(above && (open || motion.is_some()), |header| {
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
                body = body.child(self.dock_status_row(row, index, p, cx));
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

    /// One status: the gray mark, its title, the thread that sent it and when. A click opens the
    /// page (which moves it to Recent), or a to-do style status's floating card; under the pointer
    /// the time gives way to the Seen check.
    fn dock_status_row(
        &self,
        row: &Value,
        index: usize,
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
        let thread = text(row, "thread");
        let sent = text(row, "sent");
        let sent_title = text(row, "sentTitle");
        // One line; a cut title shows its whole text on hover (CDXC:Coordinators 2026-12-09 in
        // work_cards.rs `dock_text_cut`).
        let title = text(row, "title");
        let thread_room = if thread.is_empty() {
            0.0
        } else {
            DOCK_GAP + dock_text_width(&thread, 14.0, p, cx).min(180.0)
        };
        let end_room = DOCK_GAP + DOCK_TRAIL_BUTTON.max(dock_text_width(&sent, 14.0, p, cx));
        let title_room =
            dock_rows_width(self) - 2.0 * DOCK_ROW_PAD_X - 13.0 - DOCK_GAP - thread_room - end_room;
        let title_cut = dock_text_cut(&title, 14.0, gpui::FontWeight::NORMAL, title_room, p, cx);
        let hover = gpui::SharedString::from(format!("dock-status-hover:{key}"));
        // The time, and over it the Seen check that takes its place under the pointer, the way a
        // pinged row's ⋯ takes its age's (work_cards.rs `row_age_menu`).
        let end = div()
            .relative()
            .flex_shrink_0()
            .min_w(px(DOCK_TRAIL_BUTTON * s))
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
                                gpui_component::tooltip::Tooltip::new(sent_title.clone())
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
                        .right(px(DOCK_TRAIL_BUTTON_RIGHT * s))
                        .top_0()
                        .bottom_0()
                        .w(px(DOCK_TRAIL_BUTTON * s))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0 * s))
                        .opacity(0.0)
                        .group_hover(hover.clone(), |style| style.opacity(1.0))
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.08)))
                        .tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(seen_label.clone())
                                .build(window, cx)
                        })
                        .child(
                            svg()
                                .path("titlebar/check.svg")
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
        div()
            .id(gpui::SharedString::from(format!(
                "dock-status:{key}:{index}"
            )))
            .group(hover)
            .role(gpui::Role::Button)
            .aria_label(text(row, "title"))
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
            .child(
                svg()
                    .path(if note {
                        if text(row, "noteKind") == "suggestion" {
                            SUGGESTION_ICON
                        } else {
                            NOTE_ICON
                        }
                    } else {
                        STATUS_ICON
                    })
                    .flex_shrink_0()
                    .size(px(13.0 * s))
                    .text_color(p.card_muted),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(format!("dock-status-title:{key}")))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.foreground)
                    .child(title.clone())
                    .when(title_cut, |line| {
                        line.tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                        })
                    }),
            )
            .when(!thread.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_1()
                        .max_w(px(180.0 * s))
                        .min_w_0()
                        .truncate()
                        .text_color(p.muted)
                        .child(thread),
                )
            })
            .child(end)
            .on_click(cx.listener(move |this, _, window, cx| {
                if note {
                    this.open_dock_ask_modal(&modal_key, window, cx);
                } else {
                    this.open_work_target(open.clone(), window, cx);
                }
            }))
            .into_any_element()
    }
}
