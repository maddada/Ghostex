//! The Inbox's Pings header (gx-chat-core `extras::inbox_pings`, the dock's `pings`): "Pings" over
//! the asks at the top of the open Inbox, drawn as the Statuses header is. It folds the pings and,
//! while they show, carries a ⋯ left of the chevron with Snooze all (the dock row's snooze lengths
//! as a submenu, led by "Snooze all N for"), Mark all as read and Dismiss all. The other
//! sections show what clears them as a button with its words (`dock_header_all_button`). The GPUI
//! web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-12 SEE-ALSO: the user's decisions live in
//! packages/gx-chat-core/src/extras/inbox_pings.rs; the phone draws the same header
//! (apps/mobile/app/src/chat/native/cards/InboxPings.tsx).

use super::work_cards::{DOCK_GAP, DOCK_ROW_PAD_X, dock_group_label};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::native_sidebar::tooltips::compact_card_tooltip;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::{Value, json};

/// The pings' fold, as the chat's disclosure motion knows it (`dock_fold`).
pub(super) const PINGS_MOTION: &str = "work-dock:pings";

impl NativeChatView {
    /// The Pings header: its label, then (unfolded) a ⋯ with Snooze all, Mark all as read and Dismiss all, and
    /// its chevron. A click on the header folds or unfolds the pings; the ⋯ stops the click.
    pub(super) fn work_dock_pings_header(
        &self,
        value: &Value,
        open: bool,
        turn: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let core_open = value["folded"] != true;
        let label = text(value, "label").to_string();
        let snooze_all = value["snoozeAll"].clone();
        let mark_all = value["markAllRead"]["command"].clone();
        div()
            .id("work-dock-pings")
            .role(gpui::Role::Button)
            .aria_label(label.clone())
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
                    .child(dock_group_label(&label, p))
                    .when(value["count"].as_u64().is_some_and(|count| count > 0), |row| {
                        row.child(crate::app::element::count_badge(
                            value["count"].as_u64().unwrap_or(0).to_string(),
                            gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into(),
                            s,
                        ))
                    }),
            )
            .child({
                // While the pings show, a ⋯ holds Snooze all (a submenu of the dock row's snooze
                // lengths), Mark all as read and Dismiss all, which are rare on pings
                // (CDXC:Coordinators 2026-12-12 in gx-chat-core extras/inbox_pings.rs).
                let mut rows = Vec::new();
                if snooze_all.is_object() {
                    let mut choices = vec![json!({
                        "label": text(&snooze_all, "heading"),
                        "heading": true,
                    })];
                    choices.extend(super::option_menu::snooze_rows(
                        &snooze_all["choices"],
                        Some("modals/settings/moon.svg"),
                    ));
                    rows.push(json!({
                        "label": text(&snooze_all, "label"),
                        "iconPath": "modals/settings/moon.svg",
                        "children": choices,
                    }));
                }
                if mark_all.is_object() {
                    rows.push(json!({
                        "label": text(&value["markAllRead"], "label"),
                        "tooltip": text(&value["markAllRead"], "hint"),
                        "iconPath": "titlebar/checks.svg",
                        "command": mark_all,
                    }));
                }
                if value["dismissAll"]["command"].is_object() {
                    rows.push(json!({
                        "label": text(&value["dismissAll"], "label"),
                        "tooltip": text(&value["dismissAll"], "hint"),
                        "iconPath": "titlebar/x.svg",
                        "command": value["dismissAll"]["command"],
                    }));
                }
                let mut buttons = Vec::new();
                if open && !rows.is_empty() {
                    buttons.push(dock_header_more_button(
                        "work-dock-pings-more",
                        "More ping actions",
                        rows,
                        200.0,
                        p,
                        cx,
                    ));
                }
                super::work_cards::dock_header_end(buttons, turn, p)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let next_open = this.toggle_optimistic_dock_section("pings", core_open, cx);
                this.invoke(
                    json!({ "type": "inboxPings", "op": if next_open { "unfold" } else { "fold" } }),
                    cx,
                );
            }))
            .into_any_element()
    }
}

/// The one thing a dock header does with all of its rows (Clear all, Approve all, Mark all as
/// read), as a button with its words, running `command` (which keeps an Undo toast); it stops the
/// header's own click. Hovering says what it does (`hint`, gx-chat-core `inbox_hints`).
pub(super) fn dock_header_all_button(
    id: impl Into<gpui::SharedString>,
    label: String,
    hint: &str,
    command: Value,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let fills = p.neutral_button_fills();
    div()
        .id(id.into())
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .h(px(22.0 * s))
        .px(px(8.0 * s))
        .flex()
        .items_center()
        .rounded(px(6.0 * s))
        .bg(fills.rest)
        .hover(move |style| style.bg(fills.hover))
        .active(move |style| style.bg(fills.pressed))
        .chat_cursor_pointer()
        .text_size(px(12.0 * s))
        .text_color(p.foreground)
        .whitespace_nowrap()
        .child(label)
        .when(!hint.is_empty(), |button| {
            let hint = hint.to_string();
            button.tooltip(move |window, cx| compact_card_tooltip(hint.clone(), 280.0, window, cx))
        })
        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            cx.stop_propagation();
            this.invoke(command.clone(), cx);
        }))
        .into_any_element()
}

/// A quiet ⋯ for a dock header (the Inbox title, the Pings and Statuses headers): no fill, a hover
/// wash, and the chat's dropdown with `rows` on click; it stops the header's own click.
///
/// CDXC:Coordinators 2026-12-10 DECISION: User: "please move snooze all and mark all read on the
/// headers of pings and statuses to be under 3 dots that appear to the left of the chevron" and
/// "remove the circle bg around the 3 dots next to the word Inbox". The phone matches
/// (apps/mobile/app/src/chat/native/cards/InboxPings.tsx, InboxStatuses.tsx).
pub(super) fn dock_header_more_button(
    id: &'static str,
    label: &'static str,
    rows: Vec<Value>,
    menu_width: f32,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_shrink_0()
        .w(px(22.0 * s))
        .h(px(22.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0 * s))
        .chat_cursor_pointer()
        .hover(|style| style.bg(p.foreground.opacity(0.08)))
        .tooltip(move |window, cx| crate::app::screenshot_mode::tooltip(label).build(window, cx))
        .child(
            svg()
                .path("titlebar/dots.svg")
                .size(px(14.0 * s))
                .text_color(p.card_muted),
        )
        .on_click(
            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                let in_main = this
                    .open_main_window(cx)
                    .is_none_or(|main| main == window.window_handle());
                if in_main {
                    this.show_chat_menu_at(rows.clone(), event.position(), menu_width, window, cx);
                } else {
                    this.show_chat_menu_in_window_at(
                        rows.clone(),
                        event.position(),
                        menu_width,
                        window,
                        cx,
                    );
                }
            }),
        )
        .into_any_element()
}
