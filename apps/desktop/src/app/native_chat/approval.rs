use super::approval_text;
use super::tone_card::{ToneButton, ToneCardParts, tone_look};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

impl NativeChatView {
    /// The approval card, in the tone card's approval tone: a plain-words title from the chat core
    /// ("Claude Code wants to run a command"), the tool and folder under it, the command, then
    /// Copy on the left and Deny / Allow on the right with their keyboard hints (keyboard.rs).
    pub(super) fn render_approval(
        &self,
        prompt: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let card = &self.snapshot["questionCard"];
        let display = &card["approvalDisplay"];
        // An answered approval waits here, dimmed and held, until its prompt is gone
        // (`approvalPending`, the chat core's questions/pending_approval.rs).
        let pending = self.snapshot["approvalPending"]["card"] == "prompt";
        let busy = pending || card["busy"] == true;
        let title = Some(text(card, "approvalTitle"))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Approval request".to_string());
        let summary = text(prompt, "summary");
        // What Copy copies: the real command (Broadcast mode masks only what is drawn).
        let copy_summary =
            crate::app::screenshot_mode::real_piece(&summary, prompt["realSummary"].as_str());
        let tool = text(prompt, "tool");
        let mut body = Vec::new();
        let step = &card["approvalStep"];
        body.extend(self.plain_step(step, "card", p, cx));
        if super::plain_step::folds(step) {
            // The command is in it, folded.
        } else if summary.is_empty() {
            // Nothing to show but the question itself, so the body asks it.
            let ask = Some(text(card, "approvalAsk"))
                .filter(|ask| !ask.is_empty())
                .unwrap_or_else(|| "Allow this tool?".to_string());
            body.push(gpui::div().child(ask).into_any_element());
        } else {
            let cmd_display = &display["command"];
            let open_key = format!(
                "approval-cmd:{}:{}",
                text(prompt, "toolUseId"),
                summary.len()
            );
            let expanded = self.expanded.contains(&open_key);
            let mut column = div().flex().flex_col().gap(px(4.0 * p.scale)).child(
                approval_text::command_box_display(
                    cmd_display,
                    &summary,
                    crate::app::native_chat::tone_card::is_shell_tool(&tool),
                    expanded,
                    false,
                    p,
                ),
            );
            if approval_text::has_short(cmd_display) {
                let toggle_key = open_key.clone();
                column = column.child(
                    approval_text::expand_toggle(
                        "approval-command-toggle",
                        expanded,
                        approval_text::omitted_chars(cmd_display),
                        "Show full command",
                        "Show less",
                        p,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.expanded.remove(&toggle_key) {
                            this.expanded.insert(toggle_key.clone());
                        }
                        cx.notify();
                    })),
                );
            }
            // gxserver's own cut of a long command stays under it whatever the card shortened, as
            // on the permission card: the end shown is not the command's end, and Copy gives the
            // cut text.
            let cut = text(display, "commandCut");
            if !cut.is_empty() {
                column = column.child(
                    div()
                        .id("approval-command-cut")
                        .text_size(px(12.0 * p.scale))
                        .text_color(p.muted)
                        .child(cut),
                );
            }
            body.push(column.into_any_element());
        }
        let reason = Some(text(card, "approvalReason"))
            .filter(|r| !r.is_empty())
            .or_else(|| Some(text(prompt, "reason")).filter(|r| !r.is_empty()));
        if let Some(reason) = reason {
            let s = p.scale;
            let look = tone_look("warning", p);
            let hue = look.hue.unwrap_or(p.muted);
            let reason_child = approval_text::render_inline(&display["reason"], &reason, p);
            body.push(
                div()
                    .id("approval-reason")
                    .flex()
                    .items_start()
                    .gap(px(8.0 * s))
                    .px(px(10.0 * s))
                    .py(px(8.0 * s))
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
                    .border_1()
                    .border_color(hue.opacity(0.28))
                    .bg(hue.opacity(0.08))
                    .child(
                        gpui::svg()
                            .path(look.icon)
                            .mt(px(2.0 * s))
                            .size(px(14.0 * s))
                            .flex_shrink_0()
                            .text_color(hue),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0 * s))
                            .line_height(px(18.0 * s))
                            .text_color(p.foreground)
                            .child(reason_child),
                    )
                    .into_any_element(),
            );
        }
        body.extend(self.approval_why(&card["approvalWhy"], "card", p, cx));
        if card["reconnecting"] == true {
            body.push(super::question::reconnecting_note(p));
        }
        let mut footer_start = Vec::new();
        if pending {
            footer_start.push(super::tone_card::pending_answer_note(
                "approval-answer-pending",
                &text(&self.snapshot["approvalPending"], "sending"),
                p,
            ));
        } else {
            footer_start.extend(self.stop_asking_button(&card["approvalWhy"], "card", p, cx));
        }
        if !pending && !summary.is_empty() && !super::plain_step::folds(step) {
            footer_start.push(
                self.tone_button(
                    "approval-copy",
                    "Copy",
                    Some("titlebar/copy.svg"),
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(move |_, _, cx| {
                    crate::app::helpers::gpui_copy_to_clipboard(
                        gpui::ClipboardItem::new_string(copy_summary.clone()),
                        cx,
                    );
                })
                .into_any_element(),
            );
        }
        let hints = self.snapshot["showShortcutLabels"] != false;
        let approve_keys = super::keyboard::chat_chord_label("cmd+enter");
        let deny_key = super::keyboard::chat_chord_label("escape");
        let footer_end: Vec<AnyElement> = [
            (
                "approval-deny",
                "Deny",
                ToneButton::Secondary,
                deny_key.as_str(),
                "",
            ),
            (
                "approval-allow",
                "Allow",
                ToneButton::Primary,
                approve_keys.as_str(),
                "1",
            ),
        ]
        .into_iter()
        .map(|(id, label, kind, hint, send)| {
            let button = self.tone_button(
                id,
                label,
                None,
                kind,
                hints.then(|| hint.to_string()),
                busy,
                p,
            );
            if busy {
                button.into_any_element()
            } else {
                let action =
                    json!({"type":"answer","answer":{"kind":"approval","approvalSend":send}});
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.invoke(action.clone(), cx)))
                    .into_any_element()
            }
        })
        .collect();
        // CDXC:SessionChat 2026-10-14 DECISION: User (2026-09-07): card X buttons match Open terminal's (now Terminal view) color, outline and background, rather than a custom border and background of their own. Since "always use filled buttons everywhere" (CDXC:AppModal 2026-10-14 on `neutral_button_fills`) that is the neutral fill with no outline.
        // Autopilot's line takes the card's buttons on its own row (`autopilot_card_line`): the
        // footer keeps only "Sending…" while the answer is on its way.
        let autopilot = &self.snapshot["questionCard"]["autopilot"];
        let footer_end = if Self::has_autopilot_line(autopilot) {
            // Copy joins the buttons; "Sending…" stays in the footer.
            let mut buttons: Vec<AnyElement> = if pending {
                Vec::new()
            } else {
                footer_start.drain(..).collect()
            };
            buttons.extend(footer_end);
            footer_start.extend(self.autopilot_card_line(
                "approval-card",
                autopilot,
                buttons,
                p,
                cx,
            ));
            Vec::new()
        } else {
            footer_end
        };
        let dismiss = self
            .tone_icon_button("approval-cancel", "titlebar/x.svg", "Discard", p)
            .on_click(
                cx.listener(|this, _, _, cx| this.invoke(json!({"type":"questionCancel"}), cx)),
            )
            .into_any_element();
        self.tone_card_with_displays(
            ToneCardParts {
                look: tone_look("approval", p),
                title,
                detail: text(card, "approvalDetail"),
                trailing: if pending { Vec::new() } else { vec![dismiss] },
                body: super::tone_card::dim_pending(body, pending),
                footer_start,
                footer_note: None,
                footer_end,
            },
            None,
            Some(&display["detail"]),
            None,
            None,
            None,
            p,
        )
    }
}
