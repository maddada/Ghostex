//! The Background tasks card: "N running" and Stop all in its title row, every row on one grid
//! (icon, name, time, stop), and the outline the Background pill flashes.

use super::super::super::{
    appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView,
};
use super::{
    BACKGROUND_ACTIVITY_HEIGHT, BACKGROUND_FINISHED_GAP, BACKGROUND_FINISHED_KEY,
    BACKGROUND_ICON_WIDTH, BACKGROUND_STOP_WIDTH, NOTE_HEIGHT, ROW_HEIGHT, fold_chevron, str_of,
    swatch,
};
use crate::app::helpers::ThrottledAnimationExt;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, rgb, svg,
};
use serde_json::Value;
use std::time::Duration;

/// Why Stop all cannot be used for this computer or agent, said once under the running commands.
pub(super) fn background_stop_reason(section: &Value) -> Option<&str> {
    let stop = &section["stop"];
    stop["reason"]
        .as_str()
        .map(str::trim)
        .filter(|reason| stop["disabled"] == true && !reason.is_empty())
}

impl NativeChatView {
    /// CDXC:SessionDetails 2026-12-05 DECISION:
    /// From the "Background tasks: a tidier card" page (Q574, option A, taken as recommended): when the Background pill opens the panel, the Background tasks card is scrolled to the top and its outline flashes twice, the sidebar's jump-to-a-session outline and timing (`native_sidebar/scroll.rs`, `paint_flash_ring`), white on dark themes and light blue on light ones. A ring opening the panel does not flash.
    ///
    /// The outline is painted where the card is, from the moment `keep_card_at_top` first finds the card at the top (so it is not spent while the card is still out of view), and it outlives the jump that started it.
    pub(super) fn background_flash(&self, p: &ChatAppearance) -> Option<AnyElement> {
        let pill_jump = self.session_details.to_card == Some("background")
            && self.session_details.to_card_since.is_some();
        let flash = self.session_details.flash.clone();
        let running = flash.get().is_some_and(|start| {
            start.elapsed().as_secs_f32() < crate::app::native_sidebar::FLASH_SECONDS
        });
        if !pill_jump && !running {
            return None;
        }
        let s = p.scale;
        let color: Hsla = rgb(if p.light { 0x93c5fd } else { 0xffffff }).into();
        Some(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    if let Some(start) = flash.get() {
                        crate::app::native_sidebar::paint_flash_ring(
                            bounds,
                            start,
                            px(10.0 * s),
                            color,
                            s,
                            window,
                        );
                    }
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    /// The end of the Background tasks title row: "N running" and the Stop all button
    /// (CDXC:SessionDetails 2026-12-05 in gx-chat-core's `session_details/document.rs`).
    pub(super) fn background_header_trailing(
        &mut self,
        section: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let meta = section["meta"].as_str().map(|meta| {
            div()
                .flex_shrink_0()
                .text_size(px(11.5 * s))
                .text_color(p.card_muted)
                .child(meta.to_string())
        });
        let stop = &section["stop"];
        let button = stop.is_object().then(|| {
            let label = stop["buttonLabel"]
                .as_str()
                .unwrap_or("Stop all")
                .to_string();
            let command = stop["command"].clone();
            let enabled = stop["disabled"] != true && command.is_object();
            let tooltip = stop["label"]
                .as_str()
                .unwrap_or("Stop background work")
                .to_string();
            div()
                .id("session-details-stop-all")
                .role(gpui::Role::Button)
                .aria_label(tooltip.clone())
                .flex_shrink_0()
                .h(px(22.0 * s))
                .px(px(8.0 * s))
                .flex()
                .items_center()
                .gap(px(5.0 * s))
                .rounded(px(6.0 * s))
                .bg(p.foreground.opacity(0.06))
                .text_size(px(12.0 * s))
                .text_color(if enabled { p.foreground } else { p.card_muted })
                .when(enabled, |button| {
                    button
                        .chat_cursor_pointer()
                        .hover(|button| button.bg(p.foreground.opacity(0.10)))
                })
                .child(
                    svg()
                        .path("titlebar/player-stop.svg")
                        .size(px(12.0 * s))
                        .flex_shrink_0()
                        .text_color(p.card_muted),
                )
                .when_some(
                    crate::app::window::native_modal_kit::button_tooltip(&label, &tooltip, ""),
                    |button, tip| button.tooltip(tip),
                )
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if enabled {
                        this.invoke(command.clone(), cx);
                    }
                }))
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .flex_shrink_0()
            .children(meta)
            .children(button)
            .into_any_element()
    }

    /// One Background tasks row on the card's grid: the icon column, the name, the time, and the
    /// stop column when `stop_column` (the running rows), so names, times and stop buttons line up.
    #[allow(clippy::too_many_arguments)]
    fn background_row(
        &mut self,
        key: String,
        icon: AnyElement,
        text: String,
        detail: Option<String>,
        tooltip: Option<String>,
        dim: bool,
        stop_column: Option<Option<AnyElement>>,
        action: Option<Value>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let mut row = div()
            .id(SharedString::from(format!("session-details-row-{key}")))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .h(px(ROW_HEIGHT * s))
            .min_w_0()
            .px(px(2.0 * s))
            .rounded(px(5.0 * s))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(BACKGROUND_ICON_WIDTH * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if dim { p.card_muted } else { p.foreground })
                    .child(text.clone()),
            )
            .when_some(detail, |row, detail| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.0 * s))
                        .text_color(p.card_muted)
                        .child(detail),
                )
            })
            .when_some(stop_column, |row, stop| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .w(px(BACKGROUND_STOP_WIDTH * s))
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(stop),
                )
            });
        if let Some(tooltip) = tooltip.filter(|tooltip| !tooltip.is_empty()) {
            row = row.tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            });
        }
        if let Some(action) = action {
            row = row
                .role(gpui::Role::Button)
                .aria_label(text)
                .chat_cursor_pointer()
                .hover(|row| row.bg(p.foreground.opacity(0.06)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.session_details_action(&action, cx);
                }));
        }
        row.into_any_element()
    }

    pub(super) fn background_body(
        &mut self,
        section: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let mut column = div().flex().flex_col().min_w_0();
        let reduced_motion = crate::app::helpers::gpui_macos_reduce_motion_enabled();
        let running = section["running"].as_array().map_or(&[][..], Vec::as_slice);
        for (index, row) in running.iter().enumerate() {
            let stopping = row["stopping"] == true;
            let glyph = svg()
                .path("titlebar/loader2.svg")
                .size(px(12.0 * s))
                .flex_shrink_0()
                .text_color(swatch("running", p));
            let glyph = if reduced_motion {
                glyph.into_any_element()
            } else {
                glyph
                    .with_throttled_animation(
                        ("session-details-background", index),
                        Duration::from_secs(1),
                        |glyph, progress| {
                            glyph.with_transformation(gpui::Transformation::rotate(
                                gpui::percentage(progress),
                            ))
                        },
                    )
                    .into_any_element()
            };
            let stop = row["stop"].clone();
            let stop_button = stop.is_object().then(|| {
                div()
                    .id(SharedString::from(format!("session-details-stop-{index}")))
                    .role(gpui::Role::Button)
                    .aria_label("Stop this command")
                    .size(px(BACKGROUND_STOP_WIDTH * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0 * s))
                    .text_color(p.card_muted)
                    .when(!stopping, |button| {
                        button.chat_cursor_pointer().hover(|button| {
                            button
                                .bg(p.foreground.opacity(0.06))
                                .text_color(p.foreground)
                        })
                    })
                    .child(
                        svg()
                            .path("titlebar/player-stop.svg")
                            .size(px(13.0 * s))
                            .text_color(if stopping {
                                p.card_muted.opacity(0.5)
                            } else {
                                p.card_muted
                            }),
                    )
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(if stopping {
                            "Stopping…"
                        } else {
                            "Stop this command"
                        })
                        .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !stopping {
                            this.session_details_action(&stop, cx);
                        }
                    }))
                    .into_any_element()
            });
            let detail = if stopping {
                Some("stopping…".to_string())
            } else {
                row["elapsed"].as_str().map(str::to_string)
            };
            let line = self.background_row(
                format!("background-{index}"),
                glyph,
                str_of(row, "text"),
                detail,
                row["tooltip"].as_str().map(str::to_string),
                stopping,
                Some(stop_button),
                None,
                p,
                cx,
            );
            let latest_activity = row["latestActivity"]
                .as_str()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned);
            column = column
                .child(line)
                .when_some(latest_activity, |col, activity| {
                    // Under the name, in the grid's name column.
                    col.child(
                        div()
                            .h(px(BACKGROUND_ACTIVITY_HEIGHT * s))
                            .pl(px((2.0 + BACKGROUND_ICON_WIDTH + 8.0) * s))
                            .pr(px(2.0 * s))
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0 * s))
                            .line_height(px(15.0 * s))
                            .text_color(p.card_muted)
                            .child(activity),
                    )
                });
        }
        if let Some(reason) = background_stop_reason(section) {
            column = column.child(
                div()
                    .h(px(NOTE_HEIGHT * s))
                    .flex()
                    .items_center()
                    .pl(px((2.0 + BACKGROUND_ICON_WIDTH + 8.0) * s))
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5 * s))
                    .text_color(p.card_muted)
                    .child(reason.to_string()),
            );
        }
        if let Some(label) = section["finishedLabel"].as_str() {
            if !running.is_empty() {
                column = column.child(div().h(px(BACKGROUND_FINISHED_GAP * s)));
            }
            let open = section["finishedOpen"] == true;
            let finished_key = BACKGROUND_FINISHED_KEY;
            let motion = self.disclosure_frame(finished_key, open, cx);
            let toggle = section["finishedToggle"].clone();
            column = column.child(self.background_row(
                "background-finished".to_string(),
                fold_chevron(open, motion, 12.0 * s, p.card_muted),
                label.to_string(),
                None,
                None,
                true,
                None,
                Some(toggle),
                p,
                cx,
            ));
            if open || motion.is_some() {
                let mut rows = div().flex().flex_col().min_w_0();
                for (index, row) in section["finished"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let status = row["status"].as_str().unwrap_or_default();
                    let icon = match status {
                        "done" => "titlebar/circle-check.svg",
                        "failed" => "titlebar/circle-x.svg",
                        _ => "titlebar/player-stop.svg",
                    };
                    // A finished row's time runs to the card's edge: it has no stop button.
                    rows = rows.child(
                        self.background_row(
                            format!("background-finished-{index}"),
                            svg()
                                .path(icon)
                                .size(px(13.0 * s))
                                .flex_shrink_0()
                                .text_color(swatch(status, p))
                                .into_any_element(),
                            str_of(row, "text"),
                            row["detail"].as_str().map(str::to_string),
                            row["tooltip"].as_str().map(str::to_string),
                            true,
                            None,
                            None,
                            p,
                            cx,
                        ),
                    );
                }
                column = column.child(self.disclosure_body_motion(
                    finished_key,
                    motion,
                    0.0,
                    rows.into_any_element(),
                ));
            }
        }
        column.into_any_element()
    }
}
