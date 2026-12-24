//! The card at the top of the chat box while a new coordinator's first message waits in its
//! agent's input box: the user's request (two lines, Show all for the rest; the core leaves out the
//! coordinator's skill line), Edit and Start. What it says
//! and does comes from the chat core (packages/gx-chat-core/src/composer/first_message.rs, the
//! `firstMessageCard` key); this file only lays it out, quiet like a queued message's row.
//!
//! CDXC:Coordinators 2026-11-18 SEE-ALSO: the user's decision (Q3950 A: a card inside the chat
//! box) is recorded in server/src/session_chat_first_message.rs; the phone draws the same card in
//! apps/mobile/app/src/chat/native/composer/FirstMessageCard.tsx.

use super::tone_card::ToneButton;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use ghostex_gx_chat_core::transcript::line_breaks::user_line_breaks;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::json;

/// A message longer than this many characters gets Show all even on two lines (they wrap).
const LONG_TEXT_CHARS: usize = 140;

/// The words after "Coordinator" on the new-chat card's one line (the phone's NativeComposer.tsx
/// says the same).
const DRAFT_COORDINATOR_LINE: &str = "· you talk to it, it hands the work to threads";

impl NativeChatView {
    pub(super) fn render_first_message_card(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card = self.snapshot["firstMessageCard"].clone();
        if !card.is_object() {
            if self.draft_coordinator_mode && !self.pending_send && self.worktree_tray_shown() {
                return Some(self.render_draft_coordinator_card(p));
            }
            return None;
        }
        let s = p.scale;
        let busy = card["busy"] == true;
        let start_blocked = card["startBlocked"] == true;
        let expanded = card["expanded"] == true;
        let collapsed_lines = card["collapsedLines"].as_u64().unwrap_or(2) as usize;
        let message = text(&card, "text");
        let preview = text(&card, "preview");
        let expandable = card["lines"].as_u64().unwrap_or(0) as usize > collapsed_lines
            || message.chars().count() > LONG_TEXT_CHARS;
        let edit = self
            .tone_button(
                "first-message-edit",
                &text(&card, "editLabel"),
                Some("titlebar/pencil.svg"),
                ToneButton::Secondary,
                None,
                busy,
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.invoke(json!({ "type": "firstMessageEdit" }), cx);
            }));
        let start = self
            .tone_button(
                "first-message-start",
                &text(&card, "startLabel"),
                Some("titlebar/player-play.svg"),
                ToneButton::Primary,
                None,
                busy || start_blocked,
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.invoke(json!({ "type": "firstMessageStart" }), cx);
            }));
        let degraded = self.render_first_message_degraded(&card, busy, p, cx);
        let header = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.0 * s))
            .text_size(px(12.0 * s))
            .line_height(px(18.0 * s))
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(text(&card, "title")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .text_color(p.muted)
                    .child(format!("· {}", text(&card, "note"))),
            )
            .child(edit)
            .child(start);
        let has_text = !message.trim().is_empty();
        let body = has_text.then(|| {
            if expanded {
                let words = self.prompt_markdown(
                    "first-message".to_string(),
                    user_line_breaks(&message),
                    None,
                    &serde_json::Value::Null,
                    p,
                    cx,
                );
                return self.nested_scroll(
                    "first-message-text",
                    div()
                        .min_w_0()
                        .max_h(px(220.0 * s))
                        .text_color(p.primary)
                        .child(words),
                );
            }
            div()
                .id("first-message-text")
                .min_w_0()
                .text_size(px(13.0 * s))
                .line_height(px(19.0 * s))
                .text_color(p.primary)
                // GPUI clamps only when the text also asks for an ellipsis (system_cards.rs).
                .line_clamp(collapsed_lines)
                .text_ellipsis()
                .child(if preview.is_empty() {
                    message.clone()
                } else {
                    preview
                })
                .into_any_element()
        });
        let toggle = expandable.then(|| {
            let label = if expanded {
                text(&card, "showLessLabel")
            } else {
                text(&card, "showAllLabel")
            };
            div()
                .id("first-message-toggle")
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .chat_cursor_pointer()
                .flex()
                .items_center()
                .gap(px(3.0 * s))
                .text_size(px(12.0 * s))
                .line_height(px(18.0 * s))
                .text_color(p.muted)
                .hover(|style| style.text_color(p.foreground))
                .child(label)
                .child(
                    gpui::svg()
                        .path(if expanded {
                            "titlebar/chevron-up.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        })
                        .size(px(11.0 * s))
                        .text_color(p.muted),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.invoke(json!({ "type": "firstMessageToggle" }), cx);
                }))
        });
        Some(
            div()
                .id("first-message-card")
                .role(gpui::Role::Group)
                .aria_label(text(&card, "title"))
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(4.0 * s))
                .mb(px(6.0 * s))
                .pl(px(12.0 * s))
                .pr(px(8.0 * s))
                .py(px(8.0 * s))
                .rounded(px(12.0 * s))
                .border_1()
                .border_color(p.border.opacity(0.58))
                .bg(p.card_row)
                .when(busy, |this| this.opacity(0.7))
                .child(header)
                .children(body)
                .children(toggle)
                .children(degraded)
                .into_any_element(),
        )
    }

    /// The card's confirm line while the model and effort it would start on may give a degraded
    /// experience (CDXC:Coordinators 2026-11-18 on gx-chat-core `first_message::DEGRADED_TEXT`):
    /// the model warning's amber mark, its words, and Confirm, which Start waits on.
    fn render_first_message_degraded(
        &mut self,
        card: &serde_json::Value,
        busy: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let words = card["degradedText"].as_str()?.to_string();
        let s = p.scale;
        let confirmed = card["degradedConfirmed"] == true;
        let label = if confirmed {
            text(card, "confirmedLabel")
        } else {
            text(card, "confirmLabel")
        };
        let confirm = self
            .tone_button(
                "first-message-confirm-model",
                &label,
                Some(if confirmed {
                    "titlebar/check.svg"
                } else {
                    "titlebar/alert-triangle.svg"
                }),
                ToneButton::Secondary,
                None,
                busy,
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.invoke(json!({ "type": "firstMessageConfirmModel" }), cx);
            }));
        Some(
            div()
                .id("first-message-degraded")
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(6.0 * s))
                .pt(px(4.0 * s))
                .text_size(px(12.0 * s))
                .line_height(px(18.0 * s))
                .text_color(p.muted)
                .child(
                    gpui::svg()
                        .path("titlebar/alert-triangle.svg")
                        .flex_shrink_0()
                        .size(px(12.0 * s))
                        .text_color(gpui::rgb(super::chat_pills::ATTENTION_COLOR)),
                )
                .child(div().flex_1().min_w_0().text_ellipsis().child(words))
                .child(confirm)
                .into_any_element(),
        )
    }

    /// None for ordinary chats, otherwise whether to edit the unsent draft.
    pub(super) fn control_panel_target(&self) -> Option<bool> {
        if self.collab_guest() {
            return None;
        }
        if self.snapshot["firstMessageCard"].is_object() {
            return Some(false);
        }
        if self.draft_coordinator_mode && !self.pending_send && self.worktree_tray_shown() {
            return Some(true);
        }
        (self.snapshot["coordinatorControl"] == true).then_some(false)
    }

    pub(super) fn control_panel_pill(&self) -> Option<serde_json::Value> {
        let draft = self.control_panel_target()?;
        let label = if draft && self.coordinator_control.is_some() {
            "Control panel · Edited"
        } else {
            "Control panel"
        };
        Some(json!({
            "id": super::chat_pills::CONTROL_PANEL,
            "label": label,
            "ariaLabel": label,
            "hint": "Edit thread rules, profiles, memory and instructions"
        }))
    }

    pub(super) fn open_control_panel(&self, cx: &mut Context<Self>) {
        let Some(draft) = self.control_panel_target() else {
            return;
        };
        let Some(app) = self.config.app.clone() else {
            return;
        };
        let chat = cx.weak_entity();
        let remote = self.config.remote.clone();
        let target = self.pending_draft_target.clone().filter(|_| draft);
        let project = target
            .as_ref()
            .map(|t| t.project_id.clone())
            .unwrap_or_else(|| self.config.project_id.clone());
        let sid = if draft {
            String::new()
        } else {
            self.config.session_id.clone()
        };
        let initial = if draft {
            self.coordinator_control.clone()
        } else {
            None
        };
        cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    let remote=match target {
                        None=>remote,
                        Some(t) if t.machine_id==ghostex_gx_core::LOCAL_MACHINE_ID=>None,
                        Some(t)=>match app.gpui_remote_gxserver_request_target(&t.machine_id){
                            Some(remote)=>Some(remote),
                            None=>{
                                let _=chat.update(cx,|view,cx|{view.error=Some("Connect to the selected computer to edit its control panel.".into());cx.notify()});
                                return;
                            }
                        }
                    };
                    app.open_coordinator_control(chat, remote, project, sid, initial, cx)
                });
            });
    }

    /// The one line inside the chat box while the draft's "Coordinator" chip is on: the crown,
    /// "Coordinator", what it does, and an ⓘ whose tooltip holds the four "Recommended" points.
    /// The bootstrap line (gx-chat-core `COORDINATOR_GUIDE_LINE`) is still sent first (composer.rs)
    /// but never shown.
    ///
    /// CDXC:Coordinators 2026-12-08 DECISION:
    /// User (Coordinator start card options, Q2 "A"): the new-chat card with the Coordinator chip on is one line, "Coordinator · you talk to it, it hands the work to threads", with an ⓘ that shows the four Recommended points on hover (tap on the phone). The hidden first line is no longer shown: "the user doesn't need to know about the 1st message we're attaching he can just start by sending his first message right away". Supersedes the card that showed the guide line and the bullets.
    /// SEE-ALSO: apps/mobile/app/src/chat/native/composer/NativeComposer.tsx (the phone's line), gx-core `NEW_ORCHESTRATOR_BENEFITS` (the points).
    fn render_draft_coordinator_card(&self, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        let benefits = ghostex_gx_core::NEW_ORCHESTRATOR_BENEFITS;
        div()
            .id("draft-coordinator-card")
            .role(gpui::Role::Group)
            .aria_label("Coordinator")
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.0 * s))
            .mb(px(6.0 * s))
            .pl(px(4.0 * s))
            .pr(px(2.0 * s))
            .text_size(px(12.0 * s))
            .line_height(px(18.0 * s))
            .child(
                gpui::svg()
                    .path("titlebar/coordinator-crown.svg")
                    .flex_shrink_0()
                    .size(px(13.0 * s))
                    .text_color(p.muted),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child("Coordinator"),
            )
            .child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .text_color(p.muted)
                    .child(DRAFT_COORDINATOR_LINE),
            )
            .child(
                div()
                    .id("draft-coordinator-info")
                    .role(gpui::Role::Button)
                    .aria_label(benefits.replace('\n', " "))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(18.0 * s))
                    .rounded_full()
                    .hover(|style| style.bg(p.foreground.opacity(0.14)))
                    .child(
                        gpui::svg()
                            .path(crate::app::consts::TITLEBAR_ICON_INFO)
                            .size(px(13.0 * s))
                            .text_color(p.muted),
                    )
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .tooltip_stays_on_press()
                    .tooltip(move |window, cx| {
                        crate::app::native_sidebar::tooltips::compact_card_tooltip(
                            benefits.to_owned(),
                            300.0,
                            window,
                            cx,
                        )
                    }),
            )
            .into_any_element()
    }
}
