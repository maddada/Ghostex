//! The Cloud Box part of the new chat's tray: the boot progress card the first message waits with
//! (Q1009). The box picker opens from the bar's last part (`worktree_tray.rs`). gx-chat-core builds
//! both (`packages/gx-chat-core/src/menus/cloud_box.rs`): the picker is a list of the chat menu's
//! own rows and the card a list of steps, so this file only lays them out. The phone draws the same
//! in `apps/mobile/app/src/chat/native/composer/BoxPicker.tsx`.
use super::{appearance::ChatAppearance, state::NativeChatView};
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div, px, rgb, svg};
use serde_json::Value;

const DONE_COLOR: u32 = 0x22c55e;
const FAILED_COLOR: u32 = 0xef4444;

/// The disclosure key of the setup card's running step: one move runs at a time, so one key.
const SETUP_OUTPUT_KEY: &str = "worktree-setup-output";

impl NativeChatView {
    /// The boot progress card under the tray's row: the waiting message, then one line per step
    /// with its time. A worktree setup step's output shows under it when it failed, or once its
    /// chevron opens it while it runs (`tailFolded`, CDXC:Worktrees 2026-12-03 Q5903 in gx-chat-core
    /// menus/draft_worktree.rs).
    pub(crate) fn render_cloud_box_card(
        &self,
        card: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let mut lines = div().flex().flex_col().gap(px(3.0 * s)).pt(px(6.0 * s));
        if let Some(message) = card["message"].as_str().filter(|text| !text.is_empty()) {
            lines = lines.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .min_w_0()
                    .pb(px(2.0 * s))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(p.primary)
                            .child(message.to_owned()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(p.muted)
                            .child("· waiting for the box"),
                    ),
            );
        }
        for step in card["steps"].as_array().into_iter().flatten() {
            let state = step["state"].as_str().unwrap_or("waiting");
            let (icon, color) = match state {
                "done" => ("titlebar/check.svg", Some(rgb(DONE_COLOR))),
                "running" => ("titlebar/loader2.svg", None),
                "failed" => ("titlebar/alert-triangle.svg", Some(rgb(FAILED_COLOR))),
                _ => ("titlebar/circle.svg", None),
            };
            // A running worktree setup step counts up in whole seconds, so a long setup command
            // shows it is moving (CDXC:Worktrees 2026-12-03 in gx-chat-core menus/draft_worktree.rs).
            let seconds = step["seconds"].as_f64().and_then(|seconds| match state {
                "done" => Some(format!("{seconds:.1} s")),
                "running" => Some(format!("{seconds:.0} s")),
                _ => None,
            });
            let tail: Vec<String> = step["tail"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            let folded = step["tailFolded"].as_bool() == Some(true) && !tail.is_empty();
            let open = folded && self.expanded.contains(SETUP_OUTPUT_KEY);
            let tail = if folded && !open { Vec::new() } else { tail };
            let label = match step["detail"].as_str().filter(|_| state == "failed") {
                Some(detail) => format!("{} · {detail}", step["label"].as_str().unwrap_or("")),
                None => step["label"].as_str().unwrap_or("").to_owned(),
            };
            lines = lines.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0 * s))
                    .min_w_0()
                    .text_color(if state == "waiting" {
                        p.muted
                    } else {
                        p.primary
                    })
                    .child({
                        let icon = svg().path(icon).size(px(12.0 * s)).flex_shrink_0();
                        match color {
                            Some(color) => icon.text_color(color),
                            None => icon.text_color(p.muted),
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .when_some(seconds, |line, seconds| {
                        line.child(div().flex_shrink_0().text_color(p.muted).child(seconds))
                    })
                    .when(folded, |line| {
                        line.child(self.card_chevron(SETUP_OUTPUT_KEY.to_owned(), open, p, cx))
                    }),
            );
            // The setup command's last lines, under its step, lined up with the step's words.
            if !tail.is_empty() {
                lines = lines.child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .pl(px(19.0 * s))
                        .pb(px(2.0 * s))
                        .font_family(super::fonts::CHAT_MONO)
                        .text_size(px(11.5 * s))
                        .text_color(p.muted)
                        .children(tail.into_iter().map(|line| {
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(line)
                        })),
                );
            }
        }
        lines.into_any_element()
    }
}
