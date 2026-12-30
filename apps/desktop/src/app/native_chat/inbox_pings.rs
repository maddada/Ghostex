//! The Inbox's Pings header (gx-chat-core `extras::inbox_pings`, the dock's `pings`): "Pings" over
//! the asks at the top of the open Inbox, drawn as the Statuses header is. It folds the pings, has a
//! clock for Snooze all under the pointer, and while they show, a ⋯ left of the chevron with Snooze all
//! (the dock row's snooze lengths as a submenu, led by "Snooze all N for"), Mark all as read and Dismiss all. What clears or
//! approves another section is in its own ⋯ too, but for Finished (`dock_header_clear_button`). The
//! GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-12 SEE-ALSO: the user's decisions live in
//! packages/gx-chat-core/src/extras/inbox_pings.rs; the phone draws the same header
//! (apps/mobile/app/src/chat/native/cards/InboxPings.tsx).

use super::row_rest::header_buttons;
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
    /// The Pings header: its label, Snooze all's clock, then (unfolded) a ⋯ with Snooze all, Mark all as read and Dismiss all, and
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
            .group("work-dock-pings")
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
                    .when(
                        value["count"].as_u64().is_some_and(|count| count > 0),
                        |row| {
                            row.child(crate::app::element::count_badge(
                                value["count"].as_u64().unwrap_or(0).to_string(),
                                gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR)
                                    .into(),
                                s,
                            ))
                        },
                    ),
            )
            .child({
                // While the pings show, a ⋯ holds Merge everything (CDXC:Inbox 2026-12-30 in
                // gx-chat-core extras/inbox_dismiss_all.rs), Snooze all (a submenu of the dock row's snooze
                // lengths), Mark all as read and Dismiss all, which are rare on pings
                // (CDXC:Coordinators 2026-12-12 in gx-chat-core extras/inbox_pings.rs).
                let mut rows = Vec::new();
                if value["mergeAll"]["command"].is_object() {
                    rows.push(json!({
                        "label": text(&value["mergeAll"], "label"),
                        "tooltip": text(&value["mergeAll"], "hint"),
                        "iconPath": "titlebar/git-merge.svg",
                        "command": value["mergeAll"]["command"],
                    }));
                }
                rows.extend(snooze_all_row(&snooze_all));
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
                buttons.extend(dock_header_snooze_button(
                    "work-dock-pings-snooze",
                    &snooze_all,
                    p,
                    cx,
                ));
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
                let buttons = header_buttons(
                    buttons,
                    "work-dock-pings".into(),
                    self.header_menu_open("work-dock-pings"),
                    p,
                );
                super::work_cards::dock_header_end(buttons, turn, p)
            })
            .child(self.board.dock_opened.row())
            .on_click(cx.listener(move |this, _, _, cx| {
                let open = this.effective_dock_section_open("pings", core_open);
                this.press_dock_section("pings", open, cx);
            }))
            .into_any_element()
    }
}

/// Snooze all's lengths under "Snooze all N for", from the core's `{label, heading, choices}`.
fn snooze_all_choices(all: &Value) -> Vec<Value> {
    let heading = json!({ "label": text(all, "heading"), "heading": true });
    let moon = Some("modals/settings/moon.svg");
    std::iter::once(heading)
        .chain(super::option_menu::snooze_rows(&all["choices"], moon))
        .collect()
}

/// Snooze all as a row of a header's ⋯, its lengths a submenu.
fn snooze_all_row(all: &Value) -> Option<Value> {
    all.is_object().then(|| {
        json!({
            "label": text(all, "label"),
            "iconPath": "modals/settings/moon.svg",
            "children": snooze_all_choices(all),
        })
    })
}

/// Snooze all on a header, folded or not: a clock that opens the lengths. `None` with nothing to
/// snooze (CDXC:Coordinators 2026-12-27 in gx-chat-core extras/inbox_snooze_all.rs).
pub(super) fn dock_header_snooze_button(
    id: impl Into<gpui::SharedString>,
    all: &Value,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> Option<AnyElement> {
    all.is_object().then(|| {
        dock_header_menu_button(
            id,
            "titlebar/clock.svg",
            ghostex_gx_chat_core::extras::inbox_snooze_all::LABEL,
            snooze_all_choices(all),
            200.0,
            p,
            cx,
        )
    })
}

/// What a header does with all of its rows at once (`all`, the core's `{label, hint, command}`,
/// which keeps an Undo): a row with `menu_icon` in a ⋯, or two check marks without one. Never a button in words
/// (CDXC:Inbox 2026-12-26 on `clear_button` in native_inbox/parts.rs).
pub(super) fn dock_header_all(
    id: impl Into<gpui::SharedString>,
    menu_icon: Option<&'static str>,
    snooze_all: &Value,
    queue_all: &Value,
    all: &Value,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let label = text(all, "label");
    let Some(icon) = menu_icon else {
        let command = all["command"].clone();
        return dock_header_clear_button(id, label, &text(all, "hint"), command, p, cx);
    };
    let rows = [(queue_all, "titlebar/playlist-add.svg"), (all, icon)]
        .into_iter()
        .filter(|(all, _)| all["command"].is_object())
        .map(|(all, icon)| {
            json!({
                "label": text(all, "label"),
                "tooltip": text(all, "hint"),
                "iconPath": icon,
                "command": all["command"],
            })
        });
    let rows = snooze_all_row(snooze_all).into_iter().chain(rows).collect();
    dock_header_more_button(id, "More", rows, 200.0, p, cx)
}

/// Clears a header's rows with one press: two check marks, with its words and what it does (`hint`,
/// gx-chat-core `inbox_hints`) on hover. It stops the header's own click.
fn dock_header_clear_button(
    id: impl Into<gpui::SharedString>,
    label: String,
    hint: &str,
    command: Value,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let tip = format!("{label}\n{hint}").trim_end().to_string();
    div()
        .id(id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_shrink_0()
        .size(px(22.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0 * s))
        .chat_cursor_pointer()
        .hover(|style| style.bg(p.foreground.opacity(0.08)))
        .child(
            svg()
                .path("titlebar/checks.svg")
                .size(px(14.0 * s))
                .text_color(p.card_muted),
        )
        .tooltip(move |window, cx| compact_card_tooltip(tip.clone(), 280.0, window, cx))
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
    id: impl Into<gpui::SharedString>,
    label: &'static str,
    rows: Vec<Value>,
    menu_width: f32,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    dock_header_menu_button(id, "titlebar/dots.svg", label, rows, menu_width, p, cx)
}

/// A quiet icon button of a dock header; the caller adds its click, which has to stop the header's own.
pub(super) fn dock_header_icon_button(
    id: impl Into<gpui::SharedString>,
    icon: &'static str,
    label: &'static str,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_shrink_0()
        .size(px(22.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0 * s))
        .chat_cursor_pointer()
        .hover(|style| style.bg(p.foreground.opacity(0.08)))
        .tooltip(move |window, cx| crate::app::screenshot_mode::tooltip(label).build(window, cx))
        .child(svg().path(icon).size(px(14.0 * s)).text_color(p.card_muted))
}

/// [`dock_header_more_button`] with an icon of its own.
fn dock_header_menu_button(
    id: impl Into<gpui::SharedString>,
    icon: &'static str,
    label: &'static str,
    rows: Vec<Value>,
    menu_width: f32,
    p: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
) -> AnyElement {
    let id: gpui::SharedString = id.into();
    let name = id.to_string();
    dock_header_icon_button(id, icon, label, p)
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
                // The header keeps its buttons while this menu is open.
                this.board.dock_menu_row = this
                    .option_menu
                    .as_ref()
                    .map(|menu| (name.clone(), menu.entity_id()));
                cx.notify();
            }),
        )
        .into_any_element()
}
