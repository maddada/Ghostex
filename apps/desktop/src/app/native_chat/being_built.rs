//! The Inbox's Being built group (gx-chat-core `extras::being_built`, the dock's `beingBuilt`):
//! a header with its count beside Snoozed and Recent that folds open in place, its pages under it.
//! A click on a page's row opens the user's whole message in the Inbox's floating panel
//! (being_built_panel.rs).
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User, of the Being built row: "when i click here please expand this area don't open the pop up for me like this". The row folds open in place like Statuses, Snoozed and Recent (chevron turns, the pages show under it, a click again folds it) instead of opening a list over the chat; the floating list is gone. The fold follows the core's `open`, which the phone reads as its sheet.
//! SEE-ALSO: server/src/coordinators/coming_pages.rs (the pages and the user's first decision), apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx (the phone's sheet).

use super::chat_text_look::PROSE_SIZE;
use super::work_cards::{
    DOCK_GAP, DOCK_ROW_PAD_X, dock_group_label, dock_group_line, dock_rows_width, dock_text_cut,
    dock_text_width,
};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::Value;

/// The fold's motion key (work_cards/dock.rs `dock_fold`).
const BEING_BUILT_MOTION: &str = "work-dock:being-built";
/// A row's icon and the gap after it: where titles start, so a page's lines sit under its title.
const ICON: f32 = 13.0;

/// The pink of a row whose thread waits on the user (its dot and its progress line): the pink every
/// question waiting on the user takes (ask_card.rs), #f472b6 on a dark chat, #be185d on a light one.
fn waiting_pink(p: &ChatAppearance) -> gpui::Hsla {
    gpui::rgb(if p.light {
        super::marked_look::NEED_LIGHT
    } else {
        super::marked_look::NEED_DARK
    })
    .into()
}

/// The dot that starts a row (core `dot`): green while the work runs, pink while it waits on the
/// user, grey once it stopped.
fn state_dot(dot: &str, p: &ChatAppearance) -> gpui::Hsla {
    match dot {
        "waiting" => waiting_pink(p),
        "stopped" => p.card_muted,
        _ => p.success(),
    }
}

impl NativeChatView {
    /// The dock's Being built group: its label ("In progress") and its count, with no icon (user: "nothing of the headers should have icon"), and a chevron
    /// that turns as it folds open; open, its pages follow. With rows `above` it, the groups' hairline runs along its top while it is open or
    /// moving, as Snoozed's and Recent's do.
    pub(super) fn work_dock_being_built(
        &mut self,
        value: &Value,
        above: bool,
        open_above: &mut bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let core_open = value["open"] == true;
        let open = self.effective_dock_section_open("beingBuilt", core_open);
        let (motion, turn) = self.dock_fold(BEING_BUILT_MOTION, open, cx);
        let line_above = above && (open || motion.is_some() || *open_above);
        *open_above = open || motion.is_some();
        let header = div()
            .id("work-dock-being-built")
            .role(gpui::Role::Button)
            .aria_label(text(value, "countLabel").to_string())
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
                        p.foreground,
                        s,
                    )),
            )
            .child(super::work_cards::dock_header_end(Vec::new(), turn, p))
            .when(line_above, |header| header.child(dock_group_line(p)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let next_open = this.toggle_optimistic_dock_section("beingBuilt", core_open, cx);
                this.invoke(
                    serde_json::json!({ "type": "beingBuilt", "op": if next_open { "open" } else { "close" } }),
                    cx,
                );
            }));
        let mut out = vec![header.into_any_element()];
        if open || motion.is_some() {
            let entries: Vec<Value> = value["panel"]["entries"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut body = div().w_full().min_w_0().flex().flex_col();
            for (index, entry) in entries.iter().enumerate() {
                body = body.child(self.being_built_entry(entry, index, p, cx));
            }
            let body = body.into_any_element();
            out.push(self.disclosure_body_motion(BEING_BUILT_MOTION, motion, 0.0, body));
        }
        out
    }

    /// One row under the open group: its state dot, title and short age, the worker's progress
    /// line, and Restart and Drop on a stopped one. A click on the row opens the message in the
    /// floating panel.
    fn being_built_entry(
        &self,
        entry: &Value,
        index: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let indent = px((ICON + DOCK_GAP) * s);
        // Every line is one line, so the rows keep one height; a cut title or description shows
        // its whole text on hover (CDXC:Coordinators 2026-12-09 in work_cards/sizes.rs `dock_text_cut`).
        let lines_room = dock_rows_width(self) - 2.0 * DOCK_ROW_PAD_X - ICON - DOCK_GAP;
        // At rest one word at its right: its state, or its age without one. Pointed at, both, or its
        // buttons (CDXC:Inbox 2026-12-27 in gx-chat-core extras/row_asks.rs).
        let rest_name = format!("built:{index}");
        let at_rest = super::row_rest::pointer_can_hover() && !self.row_pointed_at(&rest_name);
        let has_buttons = (entry["buttons"].as_array()).is_some_and(|all| !all.is_empty());
        let states = entry["stateShown"] != false && (at_rest || !has_buttons);
        let title = text(entry, "title").to_string();
        let tag = text(entry, "tag");
        let age = text(entry, "age");
        let mut title_room = lines_room;
        if !tag.is_empty() {
            title_room -= 6.0 + 14.0 + dock_text_width(&tag, 11.0, p, cx);
        }
        if entry["stateShown"] != false {
            title_room -= DOCK_GAP + dock_text_width(&text(entry, "stateLabel"), 13.0, p, cx);
        }
        if !age.is_empty() || !text(entry, "agent").is_empty() {
            title_room -= DOCK_GAP + 17.0 + dock_text_width(&age, 12.0, p, cx);
        }
        let title_cut = dock_text_cut(&title, PROSE_SIZE, FontWeight::NORMAL, title_room, p, cx);
        let top = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .child(
                div()
                    .flex_shrink_0()
                    .size(px(ICON * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(7.0 * s))
                            .rounded_full()
                            .bg(state_dot(&text(entry, "dot"), p)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .child(
                        div()
                            .id(("being-built-title", index))
                            .min_w_0()
                            .truncate()
                            .text_color(p.foreground)
                            .child(title.clone())
                            .when(title_cut, |line| {
                                line.tooltip(move |window, cx| {
                                    crate::app::screenshot_mode::tooltip(title.clone())
                                        .build(window, cx)
                                })
                            }),
                    )
                    // A coming Live page's "Page" tag (core `tag`), so it reads apart from tasks.
                    .when(!text(entry, "tag").is_empty(), |title| {
                        title.child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.0 * s))
                                .rounded_full()
                                .border_1()
                                .border_color(p.foreground.opacity(0.14))
                                .text_size(px(11.0 * s))
                                .text_color(p.card_muted)
                                .child(text(entry, "tag").to_string()),
                        )
                    }),
            )
            // A page that is simply in progress says nothing here: the list's header says it.
            .when(states, |top| {
                top.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .child(text(entry, "stateLabel").to_string()),
                )
            });
        // The agent's icon and the short age at the title line's end; the thread's name, the
        // full "asked 33m ago" and why a page stopped are in its tooltip (core `ageTooltip`).
        let agent = text(entry, "agent");
        let agent_icon = crate::app::helpers::workspace_tab_agent_icon_path(&agent);
        let ages = match at_rest {
            true => !states,
            false => !has_buttons,
        };
        let top = top.when(ages && (!age.is_empty() || agent_icon.is_some()), |top| {
            let tooltip = text(entry, "ageTooltip").to_string();
            top.child(
                div()
                    .id(("being-built-age", index))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0 * s))
                    .text_size(px(12.0 * s))
                    .text_color(p.card_muted)
                    .children(agent_icon.map(|asset| {
                        svg()
                            .path(asset)
                            .flex_shrink_0()
                            .size(px(12.0 * s))
                            .text_color(super::new_session_welcome::brand_logo_color(&agent, p))
                    }))
                    .child(age.to_string())
                    .when(!tooltip.is_empty(), |age| {
                        age.tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                        })
                    }),
            )
        });
        let ask = text(entry, "ask");
        let waiting = text(entry, "dot") == "waiting";
        // Restart and Drop on a stopped page; the row itself opens the message (core `open`).
        let buttons: Vec<Value> = entry["buttons"].as_array().cloned().unwrap_or_default();
        let open = entry["open"].clone();
        let thread = entry["thread"].clone();
        let fills = p.neutral_button_fills();
        let top = top.when(!at_rest && !buttons.is_empty(), |top| {
            top.child(
                div()
                    // No taller than the title's line, so the row keeps its height.
                    .h(px(super::chat_text_look::PROSE_LINE_HEIGHT * s))
                    .items_center()
                    .flex_shrink_0()
                    .flex()
                    .gap(px(6.0 * s))
                    .children(buttons.into_iter().enumerate().map(|(at, button)| {
                        use super::appearance::ChatFilledButton as _;
                        let command = button["command"].clone();
                        div()
                            .id(("being-built-button", index * 4 + at))
                            .aria_label(text(&button, "label").to_string())
                            .role(gpui::Role::Button)
                            .h(px(24.0 * s))
                            .px(px(9.0 * s))
                            .flex()
                            .items_center()
                            .rounded(px(6.0 * s))
                            .border_1()
                            .text_size(px(12.5 * s))
                            .text_color(p.foreground)
                            .chat_filled(fills, true)
                            .chat_cursor_pointer()
                            .child(text(&button, "label").to_string())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.invoke(command.clone(), cx);
                            }))
                    })),
            )
        });
        div()
            .id(("being-built-row", index))
            .on_hover(Self::point_at_row(rest_name, cx))
            .aria_label(format!(
                "{}, {}",
                text(entry, "title"),
                text(entry, "dotLabel")
            ))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0 * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .py(px(6.0 * s))
            .rounded(px(8.0 * s))
            .child(top)
            .when(!ask.is_empty(), |column| {
                let ask_cut = dock_text_cut(&ask, 13.0, FontWeight::NORMAL, lines_room, p, cx);
                let full = ask.clone();
                column.child(
                    div()
                        .id(("being-built-ask", index))
                        .pl(indent)
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.0 * s))
                        // User: the progress line under an In progress row "more dimmed".
                        .text_color(if waiting {
                            waiting_pink(p)
                        } else {
                            p.card_muted.opacity(0.7)
                        })
                        .child(ask.to_string())
                        .when(ask_cut, |line| {
                            line.tooltip(move |window, cx| {
                                crate::app::screenshot_mode::tooltip(full.clone()).build(window, cx)
                            })
                        }),
                )
            })
            .when(open.is_object() || thread.is_object(), |row| {
                row.role(gpui::Role::Button)
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.04)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // The thread doing the work opens when there is one (core `thread`);
                        // an Updating Live page opens the existing page directly; otherwise the
                        // message opens in the floating panel (being_built_panel.rs).
                        if thread.is_object() {
                            this.invoke(thread.clone(), cx);
                            return;
                        }
                        if open["type"] == "openResource" {
                            this.open_work_target(open.clone(), window, cx);
                            return;
                        }
                        let id = text(&open, "id").to_string();
                        this.open_being_built_panel(open.clone(), &id, cx);
                    }))
            })
            .into_any_element()
    }
}
