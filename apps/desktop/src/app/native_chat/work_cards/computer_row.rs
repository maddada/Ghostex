//! "Can't reach <computer>" in the Inbox: its row, and its bar while folded.

use ghostex_i18n::{tr, tr_sent};

use super::*;

fn spinner(p: &ChatAppearance, size: f32) -> AnyElement {
    let glyph = svg()
        .path("titlebar/loader2.svg")
        .size(px(size * p.scale))
        .text_color(p.muted);
    if crate::app::helpers::gpui_macos_reduce_motion_enabled() {
        return glyph.into_any_element();
    }
    use crate::app::helpers::ThrottledAnimationExt as _;
    glyph
        .with_throttled_animation(
            "computer-row-trying",
            std::time::Duration::from_secs(1),
            |glyph, progress| {
                glyph.with_transformation(gpui::Transformation::rotate(gpui::percentage(progress)))
            },
        )
        .keep_phase()
        .into_any_element()
}

/// The broken link before the words, or a spinner while it tries.
fn mark(row: &Value, size: f32, p: &ChatAppearance) -> AnyElement {
    if row["busy"] == true {
        return spinner(p, size);
    }
    let (icon, color) = row_mark(row, p);
    svg()
        .path(icon)
        .size(px(size * p.scale))
        .text_color(color)
        .into_any_element()
}

/// The folded bar says when the computer was last heard from only from this width.
pub(super) const BAR_AGE_MIN_WIDTH: f32 = 560.0;

impl NativeChatView {
    /// CDXC:SessionChat 2026-12-26 DECISION:
    /// User, on the row with the mouse over it: "i don't like how the retry button is just floating there in this case fam"; picked "Round-arrow button and time" with the note "Use the top bar look when the inbox is collapsed." The row ends as the others do: an arrow button that retries, then how long ago the computer was heard from. While the Inbox is folded its bar says it instead of the status ([`Self::computer_line_in_bar`]). A click elsewhere on the row still opens what to check.
    /// SEE-ALSO: the phone's ComputerRow.tsx.
    pub(super) fn computer_row(
        &self,
        row: &Value,
        focused: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let busy = row["busy"] == true;
        // "2h", or "checking…" while the computer is being checked.
        let end = if busy {
            tr_sent(&text(row, "age"))
        } else {
            tr_sent(&text(row, "shortAge"))
        };
        let line = div()
            .w_full()
            .min_w_0()
            // As tall without the button while it tries.
            .min_h(px(dock_trail_button() * s))
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .child(
                div()
                    .h(px(PROSE_LINE_HEIGHT * s))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(mark(row, 13.0, p)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.foreground)
                    .child(tr_sent(&text(row, "title"))),
            )
            .when(!busy, |line| {
                line.child(
                    self.tone_square_icon_button(
                        "computer-retry",
                        tr("Retry"),
                        "titlebar/refresh.svg",
                        false,
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(json!({ "type": "computerRetry" }), cx);
                    })),
                )
            })
            .when(!end.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(dock_trail_slot() * s))
                        .flex()
                        .justify_end()
                        .whitespace_nowrap()
                        .text_color(p.muted)
                        .child(end),
                )
            });
        let ring: gpui::Hsla = gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into();
        Self::dock_row_press("computer", line, true, p)
            // The keyboard's row looks as the others' does (row.rs).
            .when(focused, |press| {
                press
                    .bg(ring.opacity(if p.light { 0.10 } else { 0.14 }))
                    .border_l_2()
                    .border_color(ring)
                    // The line is part of the row, so its text stays where it is.
                    .pl(px(DOCK_ROW_PAD_X * s) - px(2.0))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_dock_ask_modal("computer", window, cx);
            }))
            .into_any_element()
    }

    /// The Inbox's row about the chat's computer while its list is shut, so the activity line above
    /// it says so instead.
    pub(in crate::app::native_chat) fn computer_row_while_inbox_shut(&self) -> Option<Value> {
        if self.board.dock_open_drawn {
            return None;
        }
        (self.snapshot["workDock"]["rows"]
            .as_array()
            .into_iter()
            .flatten())
        .find(|row| row["kind"] == "computer")
        .cloned()
    }

    /// The activity line's words while the chat's computer can't be reached.
    pub(in crate::app::native_chat) fn computer_line_in_bar(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let busy = row["busy"] == true;
        let seen = tr_sent(&text(row, "age"));
        let mut tip = tr_sent(&text(row, "body"));
        if !seen.is_empty() && !busy {
            let mut letters = seen.chars();
            let first = letters.next().into_iter().flat_map(char::to_uppercase);
            let seen: String = first.chain(letters).collect();
            tip = format!("{seen}. {tip}");
        }
        let v = &crate::assets::chat_working::VISUAL;
        div()
            .id("computer-bar")
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(v.gap * s))
            .child(
                div()
                    .size(px(v.spark_box * s))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mark(row, v.spark_size, p)),
            )
            .child(
                div()
                    .id("computer-bar-title")
                    .min_w_0()
                    .truncate()
                    .text_size(px(v.font_size * s))
                    .line_height(gpui::relative(1.5))
                    .text_color(p.foreground)
                    .child(tr_sent(&text(row, "title")))
                    .when(!tip.is_empty(), |title| {
                        title.tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                        })
                    }),
            )
            .when(
                !busy && !seen.is_empty() && self.board.dock_width.get() > BAR_AGE_MIN_WIDTH,
                |line| {
                    line.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(v.font_size * s))
                            .text_color(p.muted)
                            .child(seen.clone()),
                    )
                },
            )
            .when(!busy, |line| {
                line.child(
                    div()
                        .id("computer-bar-retry")
                        .role(gpui::Role::Button)
                        .aria_label(tr("Retry"))
                        .flex_shrink_0()
                        .px(px(7.0 * s))
                        .py(px(1.0 * s))
                        .rounded(px(6.0 * s))
                        .bg(p.foreground.opacity(0.08))
                        .text_size(px(v.font_size * s))
                        .text_color(p.foreground)
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.14)))
                        .child(tr("Retry"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(json!({ "type": "computerRetry" }), cx);
                        })),
                )
            })
            .into_any_element()
    }
}
