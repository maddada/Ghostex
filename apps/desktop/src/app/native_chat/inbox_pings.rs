//! The Inbox's Pings header (gx-chat-core `extras::inbox_pings`, the dock's `pings`): "Pings" over
//! the asks at the top of the open Inbox, drawn as the Statuses header is. It folds the pings and,
//! while they show, carries Snooze all (the dock row's snooze lengths in the chat's menu, led by
//! "Snooze all N for") and Mark all read. The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-07 SEE-ALSO: the user's decision lives in
//! packages/gx-chat-core/src/extras/inbox_pings.rs; the phone draws the same header
//! (apps/mobile/app/src/chat/native/cards/InboxPings.tsx).

use super::work_cards::{DOCK_CHEVRON, DOCK_GAP, DOCK_ROW_PAD_X, dock_group_label};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::{Value, json};

/// The pings' fold, as the chat's disclosure motion knows it (`dock_fold`).
pub(super) const PINGS_MOTION: &str = "work-dock:pings";
/// The header's mark: the Pings count's own dot in the Inbox bar (`group_look`), in the header's
/// quiet gray as the Statuses header's page is.
const PINGS_ICON: &str = "titlebar/circle-dot.svg";

impl NativeChatView {
    /// The Pings header: its label, then (unfolded) Snooze all and Mark all read, and its chevron.
    /// A click on the header folds or unfolds the pings; the two actions stop the click.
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
        let mark_all_label = text(&value["markAllRead"], "label").to_string();
        let action = |id: &'static str, words: String| {
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(words.clone())
                .flex_shrink_0()
                .text_color(p.muted)
                .chat_cursor_pointer()
                .hover(|style| style.text_color(p.foreground))
                .child(words)
        };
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
                    .path(PINGS_ICON)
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
                    .child(dock_group_label(&label, p)),
            )
            .when(open && snooze_all.is_object(), |header| {
                let words = text(&snooze_all, "label").to_string();
                header.child(
                    action("work-dock-pings-snooze-all", words).on_click(cx.listener(
                        move |this, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let mut rows = vec![json!({
                                "label": text(&snooze_all, "heading"),
                                "heading": true,
                            })];
                            rows.extend(
                                snooze_all["choices"].as_array().into_iter().flatten().map(
                                    |choice| {
                                        json!({
                                            "label": text(choice, "label"),
                                            "iconPath": "modals/settings/moon.svg",
                                            "command": choice["command"],
                                        })
                                    },
                                ),
                            );
                            this.show_dock_row_menu(rows, event.position(), window, cx);
                        },
                    )),
                )
            })
            .when(open && mark_all.is_object(), |header| {
                header.child(action("work-dock-pings-mark-all", mark_all_label).on_click(
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(mark_all.clone(), cx);
                    }),
                ))
            })
            .child(
                super::disclosure_motion::turned_chevron(turn, false)
                    .flex_shrink_0()
                    .size(px(DOCK_CHEVRON * s))
                    .text_color(p.card_muted),
            )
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
