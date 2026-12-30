//! A compaction's row: a thin line across the chat with its ⋯ menu, or, once automatic compaction
//! was turned off from here, a status row with the reason and an Undo under it.
//!
//! CDXC:SessionChat 2026-12-23 SEE-ALSO: packages/gx-chat-core/src/transcript/compaction.rs (the
//! user's decision, the words and the menu's rows) and
//! apps/mobile/app/src/chat/native/transcript/CompactionRow.tsx (the phone's row).

use super::{
    appearance::ChatAppearance, cards::SINGLE_LINE_CARD, cursor::ChatCursor as _,
    state::NativeChatView, status_rows::tone_color, transcript::text,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::Value;

/// The trigger id the ⋯ menu toggles shut on a second press.
const COMPACTION_MENU_TRIGGER: &str = "compaction-row-menu";
const MENU_WIDTH: f32 = 230.0;

impl NativeChatView {
    /// The newest compaction, a thin line across the chat with its words and time in the middle;
    /// how much smaller the chat got and why are its tooltip, and its ⋯ shows on hover. A change
    /// made from the menu says what it did under the line, with Undo.
    ///
    /// CDXC:SessionChat 2026-12-30 DECISION:
    /// User, of a coordinator's chat that showed nothing but "Compacted" cards, picking `center`: a compaction is a thin line, not a card. The words, the reason and the menu of 2026-12-23 (gx-chat-core `transcript/compaction.rs`) stay; the reason moves from under the row into the tooltip. The older ones fold (gx-chat-core `transcript/quiet_view.rs`).
    pub(super) fn compaction_line(
        &self,
        id: &str,
        suppressed: &Value,
        time: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let compaction = &suppressed["compaction"];
        let label = ghostex_i18n::tr_sent(&text(suppressed, "label"));
        let changed = compaction["undo"].is_object() || compaction["failed"] == true;
        let statuses = suppressed["statuses"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let mut facts: Vec<String> = statuses
            .iter()
            .map(|status| text(status, "detail"))
            .collect();
        // Claude's own idle notice says how to turn it off in a second status.
        facts.extend(statuses.iter().skip(1).map(|status| text(status, "label")));
        if !changed {
            facts.push(text(compaction, "note"));
        }
        let facts = facts
            .into_iter()
            .filter(|fact| !fact.is_empty())
            .map(|fact| ghostex_i18n::tr_sent(&fact))
            .collect::<Vec<_>>()
            .join("\n");
        let rule = || div().h(px(1.0)).flex_1().min_w(px(12.0 * s)).bg(p.border);
        let group = SharedString::from(format!("compaction-line:{id}"));
        let line = div()
            .id(group.clone())
            .group(group.clone())
            .role(gpui::Role::Status)
            .aria_label(SharedString::from(format!("{label} {time}")))
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(px(10.0 * s))
            .text_size(px(12.5 * s))
            .line_height(px(18.0 * s))
            .text_color(p.muted)
            .child(rule())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(self.find_label(&format!("compaction:{id}"), label)),
            )
            .when(!time.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .ml(px(-6.0 * s))
                        .child(time.to_string()),
                )
            })
            .children(
                self.compaction_menu_button(id, compaction, p, cx)
                    .map(|menu| {
                        div()
                            .flex_shrink_0()
                            .my(px(-3.0 * s))
                            .opacity(0.0)
                            .group_hover(group, |style| style.opacity(1.0))
                            .child(menu)
                    }),
            )
            .child(rule())
            .when(!facts.is_empty(), |line| {
                let facts = SharedString::from(facts);
                line.tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(facts.clone()).build(window, cx)
                })
            });
        let rows = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .child(line)
            .children(
                changed
                    .then(|| self.compaction_note(id, compaction, p, cx))
                    .flatten(),
            );
        if suppressed["expandable"] != true {
            return rows.into_any_element();
        }
        self.expandable_status(
            id,
            "compaction",
            rows,
            text(suppressed, "text"),
            suppressed["realText"].as_str(),
            p,
            cx,
        )
    }

    /// The ⋯ at the row's end, or nothing when there is nothing to turn off or open.
    pub(super) fn compaction_menu_button(
        &self,
        id: &str,
        compaction: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let menu = compaction["menu"]
            .as_array()
            .filter(|rows| !rows.is_empty())?;
        let menu = menu.clone();
        Some(
            div()
                .id(SharedString::from(format!("compaction-menu:{id}")))
                .role(gpui::Role::Button)
                .aria_label("Automatic compaction options")
                .flex_shrink_0()
                .size(px(24.0 * s))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0 * s))
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.08)))
                .child(
                    svg()
                        .path("titlebar/dots.svg")
                        .size(px(14.0 * s))
                        .text_color(p.card_muted),
                )
                .on_click(
                    cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        chat.menu_toggle.arm(COMPACTION_MENU_TRIGGER);
                        let at = event.position();
                        let in_main = chat
                            .open_main_window(cx)
                            .is_none_or(|main| main == window.window_handle());
                        if in_main {
                            chat.show_chat_menu_at(menu.clone(), at, MENU_WIDTH, window, cx);
                        } else {
                            chat.show_chat_menu_in_window_at(
                                menu.clone(),
                                at,
                                MENU_WIDTH,
                                window,
                                cx,
                            );
                        }
                    }),
                )
                .into_any_element(),
        )
    }

    /// The way back at the end of a model change's row (gx-chat-core `transcript/model_change.rs`):
    /// "Go back to Opus 5.6".
    pub(super) fn go_back_button(
        &self,
        id: &str,
        go_back: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let command = go_back["command"]
            .is_object()
            .then(|| go_back["command"].clone())?;
        let label = SharedString::from(ghostex_i18n::tr_sent(&text(go_back, "label")));
        Some(
            div()
                .id(SharedString::from(format!("model-go-back:{id}")))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .flex_shrink_0()
                .px(px(8.0 * s))
                .py(px(2.0 * s))
                .rounded(px(6.0 * s))
                .text_size(px(12.5 * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.primary)
                .hover(|style| style.bg(p.primary.opacity(0.14)))
                .chat_cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.handle_action(
                        &super::actions::NativeChatAction {
                            command: command.clone(),
                        },
                        window,
                        cx,
                    )
                }))
                .into_any_element(),
        )
    }

    /// The line under the row, in line with its words: why it happened, or what a change made
    /// from the menu did, with Undo.
    pub(super) fn compaction_note(
        &self,
        id: &str,
        compaction: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let note = ghostex_i18n::tr_sent(&text(compaction, "note"));
        if note.is_empty() {
            return None;
        }
        let card = &*SINGLE_LINE_CARD;
        let undo = compaction["undo"].is_object().then(|| {
            let command = compaction["undo"].clone();
            div()
                .id(SharedString::from(format!("compaction-undo:{id}")))
                .role(gpui::Role::Button)
                .aria_label("Undo")
                .flex_shrink_0()
                .px(px(8.0 * s))
                .my(px(-2.0 * s))
                .py(px(2.0 * s))
                .rounded(px(6.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.primary)
                .hover(|style| style.bg(p.primary.opacity(0.14)))
                .chat_cursor_pointer()
                .child("Undo")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.handle_action(
                        &super::actions::NativeChatAction {
                            command: command.clone(),
                        },
                        window,
                        cx,
                    )
                }))
        });
        let failed = compaction["failed"] == true;
        Some(
            div()
                .flex()
                .items_start()
                .gap(px(6.0 * s))
                .min_w_0()
                .pl(px(card.text_inset() * s))
                .pr(px(card.padding_x * s))
                .text_size(px(12.5 * s))
                .line_height(px(18.0 * s))
                .text_color(p.muted)
                .when(failed, |line| line.text_color(tone_color("error", p)))
                .child(
                    div()
                        .min_w_0()
                        .child(self.find_label(&format!("compaction-note:{id}"), note)),
                )
                .children(undo)
                .into_any_element(),
        )
    }
}
