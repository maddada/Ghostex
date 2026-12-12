//! The body of a tool permission card: the file it touches, the command, diff or input, and why
//! the agent's CLI asks. Drawn from the chat core's `approval` on `terminalNotice`
//! (`packages/gx-chat-core/src/questions/permission_card.rs`, which holds the DECISION); the
//! phone's `PermissionDetails.tsx` draws the same parts.

use super::approval_text;
use super::tone_card::tone_look;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;

impl NativeChatView {
    /// The card's details, above its choices. A folded card cuts the code to the core's start +
    /// gap + end preview (`codeDisplay`); "Show full command" / "Show less" toggles the full text.
    pub(super) fn permission_details(
        &self,
        approval: &Value,
        collapsed: bool,
        card_key: &str,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let mut parts = Vec::new();
        let path = text(approval, "path");
        if !path.is_empty() {
            parts.push(
                div()
                    .id("permission-path")
                    .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                    .text_size(px(12.0 * s))
                    .line_height(px(17.0 * s))
                    .text_color(p.card_muted)
                    .child(approval_text::render_inline(
                        &approval["pathDisplay"],
                        &path,
                        p,
                    ))
                    .into_any_element(),
            );
        }
        let code = text(approval, "code");
        if !code.is_empty() {
            let code_display = &approval["codeDisplay"];
            let shortened = approval_text::has_short(code_display);
            let code_key = format!("permission-code:{card_key}");
            let code_open = self.expanded.contains(&code_key);
            let show_full = !shortened || code_open || (!collapsed && !shortened);
            let mut well = div()
                .id("permission-code")
                .flex()
                .flex_col()
                .gap(px(4.0 * s))
                .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
                .px(px(12.0 * s))
                .py(px(10.0 * s))
                .bg(p.border.opacity(0.3))
                .text_color(p.foreground)
                .child(
                    div()
                        .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                        .text_size(px(12.0 * s))
                        .line_height(px(17.0 * s))
                        .child(approval_text::render_spans(
                            code_display,
                            &code,
                            show_full,
                            p,
                        )),
                );
            if show_full {
                well = well.max_h(px(240.0 * s)).overflow_y_scroll();
            }
            if shortened {
                let toggle_key = code_key.clone();
                let card_open_key = card_key.to_string();
                well = well.child(
                    approval_text::expand_toggle(
                        "permission-code-more",
                        code_open,
                        approval_text::omitted_chars(code_display),
                        "Show full command",
                        "Show less",
                        p,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.expanded.remove(&toggle_key) {
                            this.expanded.insert(toggle_key.clone());
                            this.expanded.insert(card_open_key.clone());
                        }
                        cx.notify();
                    })),
                );
            }
            // gxserver's own cut ("12 more lines in the terminal") stays under the code whether or
            // not the card shortened what it was given: the end shown is not the command's end.
            if !text(approval, "codeCut").is_empty() {
                well = well.child(
                    div()
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child(text(approval, "codeCut")),
                );
            }
            parts.push(well.into_any_element());
        }
        let reason = &approval["reason"];
        if reason.is_object() {
            let warning = reason["tone"] == "warning";
            let look = tone_look(if warning { "warning" } else { "info" }, p);
            let hue = look.hue.unwrap_or(p.muted);
            let label = text(reason, "label");
            let reason_text = text(reason, "text");
            parts.push(
                div()
                    .id("permission-reason")
                    .flex()
                    .items_start()
                    .gap(px(8.0 * s))
                    .px(px(10.0 * s))
                    .py(px(8.0 * s))
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
                    .border_1()
                    .when(warning, |row| {
                        row.border_color(hue.opacity(0.28)).bg(hue.opacity(0.08))
                    })
                    .when(!warning, |row| {
                        row.border_color(p.control_border.opacity(0.65))
                    })
                    .child(
                        gpui::svg()
                            .path(look.icon)
                            .mt(px(2.0 * s))
                            .size(px(14.0 * s))
                            .flex_shrink_0()
                            .text_color(if warning { hue } else { p.muted }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0 * s))
                            .line_height(px(18.0 * s))
                            .text_color(if warning { p.foreground } else { p.card_muted })
                            .when(!label.is_empty(), |column| {
                                column.child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.foreground)
                                        .child(label),
                                )
                            })
                            .child(approval_text::render_inline(
                                &reason["display"],
                                &reason_text,
                                p,
                            )),
                    )
                    .into_any_element(),
            );
        }
        parts
    }
}
