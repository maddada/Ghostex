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
use crate::app::coordinator_control_lifecycle::NewCoordinatorPanel;
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::coordinator_control::PanelPage;
use ghostex_gx_chat_core::transcript::line_breaks::user_line_breaks;
use ghostex_gx_core::MachineId;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::json;

/// A message longer than this many characters gets Show all even on two lines (they wrap).
const LONG_TEXT_CHARS: usize = 140;

impl NativeChatView {
    pub(super) fn render_first_message_card(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card = self.snapshot["firstMessageCard"].clone();
        if !card.is_object() {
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
    ///
    /// CDXC:Coordinators 2027-01-02 DECISION:
    /// User (Q4276, who sees the Control panel with its new rows): "At once, with the new Settings". Every coordinator chat has the button on every app, without a switch. Supersedes the 2026-12-30 decision that hid it under Settings > Extensions > Beta ("it's very rough ui still").
    /// SEE-ALSO: apps/desktop/src/app/window/coordinator_control.rs.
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
            "hint": "Goal, models, memory and playbook"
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
        let mut session = self.links_session_key();
        if draft {
            session.session_id.clear();
        }
        if let Some(target) = &target {
            session.project_id = target.project_id.clone();
            session.machine = match target.machine_id.as_str() {
                ghostex_gx_core::LOCAL_MACHINE_ID => MachineId::Local,
                id => MachineId::Remote(id.to_string()),
            };
        }
        let initial = self.coordinator_control.clone();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                let remote = match (target, &session.machine) {
                    (None, _) => remote,
                    (Some(_), MachineId::Local) => None,
                    (Some(_), MachineId::Remote(id)) => {
                        let Some(remote) = app.gpui_remote_gxserver_request_target(id) else {
                            let _ = chat.update(cx, |view, cx| {
                                view.error = Some(
                                    "Connect to the selected computer to edit its control panel."
                                        .into(),
                                );
                                cx.notify()
                            });
                            return;
                        };
                        Some(remote)
                    }
                };
                let new = draft.then_some(NewCoordinatorPanel { chat, initial });
                app.open_coordinator_control(session, remote, PanelPage::default(), new, cx)
            });
        });
    }
}
