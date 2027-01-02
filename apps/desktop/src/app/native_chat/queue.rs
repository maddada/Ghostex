use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use serde_json::{Value, json};

/// CDXC:SessionChat 2026-09-26 DECISION:
/// User: an undelivered row shows a small info icon whose tooltip holds the full reason, not a wrapped line of text. The tooltip is the stock chat tooltip (frosted under window glass) with a sensible maximum width, held inside the composer card so it never leaves the chat.
fn undelivered_info(
    id: &str,
    reason: String,
    composer: gpui::Bounds<gpui::Pixels>,
    color: gpui::Hsla,
    s: f32,
) -> AnyElement {
    let (left, right, max_width) = row_tooltip_bounds(composer);
    div()
        .id(format!("queue-undelivered:{id}"))
        .role(gpui::Role::Button)
        .aria_label(reason.clone())
        .size(px(20.0 * s))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .managed_tooltip_staying_on_press(
            ManagedTooltipPlacement::BelowWithin { left, right },
            None,
            None,
            move |window, cx| {
                crate::app::screenshot_mode::tooltip(reason.clone())
                    .max_w(max_width)
                    .build(window, cx)
            },
        )
        .child(
            gpui::svg()
                .path("titlebar/info-circle.svg")
                .size(px(14.0 * s))
                .text_color(color),
        )
        .into_any_element()
}

/// The edges a row's tooltip stays inside (the composer card) and its width.
fn row_tooltip_bounds(
    composer: gpui::Bounds<gpui::Pixels>,
) -> (gpui::Pixels, gpui::Pixels, gpui::Pixels) {
    // The tooltip's own 12px side margins sit inside these edges.
    let (left, right) = (composer.left(), composer.right());
    (
        left,
        right,
        (right - left - px(24.0)).min(px(320.0)).max(px(160.0)),
    )
}

/// CDXC:SessionChat 2026-11-25 DECISION:
/// User (Q4865, "chip"): the line under a queued message ("Waiting for the agent to finish
/// compacting the conversation.") used the message's own grey and read as more of the user's
/// text. The status is a clock and gxserver's short label (`waitLabel`,
/// server/src/session_chat_queue_runtime/wait_reason.rs) at the row's right, and "the full text
/// on hovering on that status pill" is its tooltip, the same stock chat tooltip as the Not sent
/// info icon. Never accent-coloured. Since 2027-01-01 it is as large as the message
/// ([`QUEUE_MENU`] has the user's words). The phone says the same (QueueList.tsx).
fn wait_mark(
    id: &str,
    label: String,
    reason: String,
    icon: &'static str,
    within: gpui::Bounds<gpui::Pixels>,
    p: &ChatAppearance,
) -> AnyElement {
    let (left, right, max_width) = row_tooltip_bounds(within);
    row_mark(icon, label, p.muted, p)
        .id(format!("queue-wait:{id}"))
        .aria_label(reason.clone())
        .managed_tooltip_with_placement(
            ManagedTooltipPlacement::BelowWithin { left, right },
            move |window, cx| {
                crate::app::screenshot_mode::tooltip(reason.clone())
                    .max_w(max_width)
                    .build(window, cx)
            },
        )
        .into_any_element()
}

/// What a row says at its right: an icon and a word or a number.
fn row_mark(icon: &'static str, label: String, color: gpui::Hsla, p: &ChatAppearance) -> gpui::Div {
    let s = p.scale;
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.0 * s))
        .text_color(color)
        .whitespace_nowrap()
        .child(
            gpui::svg()
                .path(icon)
                .size(px(14.0 * s))
                .flex_shrink_0()
                .text_color(color),
        )
        .child(label)
}

/// CDXC:SessionChat 2026-11-25 DECISION:
/// User (Q4866, "line count"): a queued message of several lines showed only its first line. The
/// row keeps that one line and adds the core's "+N lines" (`moreLines`, gx-chat-core
/// `queue_row_more`) in the status's dimmer grey, and hovering the message shows the whole of it
/// (`fullText`) in the same stock chat tooltip as the status. The phone shows it on a press
/// (QueueList.tsx).
fn queued_text(
    id: &str,
    prompt: &Value,
    tips: bool,
    within: gpui::Bounds<gpui::Pixels>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let more_lines = text(prompt, "moreLines");
    let full_text = text(prompt, "fullText");
    let line = div()
        .id(format!("queue-text:{id}"))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .when(prompt["busy"] == true, |this| this.opacity(0.7))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .child(text(prompt, "preview")),
        );
    if full_text.is_empty() {
        return line.into_any_element();
    }
    let (left, right, max_width) = row_tooltip_bounds(within);
    line.when(tips, |line| {
        line.managed_tooltip_with_placement(
            ManagedTooltipPlacement::BelowWithin { left, right },
            move |window, cx| {
                crate::app::screenshot_mode::tooltip(full_text.clone())
                    .max_w(max_width)
                    .build(window, cx)
            },
        )
    })
    .when(!more_lines.is_empty(), |line| {
        line.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(p.muted)
                .child(more_lines),
        )
    })
    .into_any_element()
}

/// The row's picture mark: a picture icon and the count; a click on it opens the message's popup
/// like the rest of the row (CDXC:SessionChat 2026-11-29 on gx-chat-core `queue_row_pictures`).
fn picture_mark(id: &str, prompt: &Value, p: &ChatAppearance) -> Option<AnyElement> {
    let count = prompt["images"].as_array().map(Vec::len)?;
    let label = text(prompt, "picturesLabel");
    (count > 0).then(|| {
        row_mark("titlebar/photo.svg", count.to_string(), p.muted, p)
            .id(format!("queue-pictures:{id}"))
            .aria_label(label.clone())
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label.clone()).build(window, cx)
            })
            .into_any_element()
    })
}

/// The queue's list among the pill menus (chat_pills.rs), and its button's trigger.
///
/// CDXC:SessionChat 2027-01-01 DECISION:
/// User, of the queue inside the chat box: "i want the text size of the queue stuff to be like the text size of the actual chat box", and "maybe not show it inside the chat box????". Of four designs (Q4130, Q4131) they picked "Button on the chat box" and "Mixed as today", with one change: "we still show the message that's going out next in the top of the chat box itself so it's clear to the user", and then "Build it" (Q4139). So the chat box holds one message, the next one, under its row of pills; a button among the pills counts what waits, is paused and was not sent, and opens the whole list over the Inbox. The button shows once there is more than the line shows. Supersedes Q3841 (the computer's queue folded from three messages on, 2026-12-30). The phone does the same (apps/mobile/app, `QueueList.tsx`).
pub(super) const QUEUE_MENU: &str = "queuedMessages";
pub(super) const QUEUE_TRIGGER: &str = "chat-pill-queue";

/// The queue's text, the chat box's own size (composer_rows.rs `TEXT_SIZE`), and its line.
const TEXT_SIZE: f32 = 14.0;
const TEXT_LINE: f32 = 20.0;
/// The chat box's line with the next message, without its 1px hairline.
const NEXT_LINE: f32 = 36.0;
/// A row of the list, and how many show before it scrolls.
const ROW_LINE: f32 = 34.0;
const ROWS_SHOWN: usize = 6;

/// Where the pill of a box without its row of pills, and its list, find the next message's line.
const NEXT_LINE_BOUNDS: &str = "queueNextLine";

/// How many messages wait, are paused and were not sent: each counts once.
///
/// CDXC:SessionChat 2027-01-01 DECISION:
/// User, of "5 queued 5 paused": "change this to say 5 paused instead of 5 queued 5 paused". Each message counts once: paused, not sent, or else queued.
struct QueueCounts {
    queued: usize,
    paused: usize,
    failed: usize,
}

impl QueueCounts {
    fn of(prompts: &[Value]) -> Self {
        let failed = |row: &&Value| row["state"] == "failed";
        let paused = |row: &&Value| row["paused"] == true && row["state"] != "failed";
        let failed = prompts.iter().filter(failed).count();
        let paused = prompts.iter().filter(paused).count();
        Self {
            queued: prompts.len() - failed - paused,
            paused,
            failed,
        }
    }

    /// "5 queued, 4 paused".
    fn words(&self) -> String {
        [
            ("{count} queued", self.queued),
            ("{count} paused", self.paused),
            ("{count} not sent", self.failed),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(template, count)| ghostex_i18n::tr_args(template, &[("count", &count.to_string())]))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// What was not sent, in the queue.
fn failed_color() -> gpui::Hsla {
    gpui::rgb(0xef9999).into()
}

/// The look of the row that is being dragged, `lift` (0 to 1) of the way off the list: the same row
/// on the chat box's own colour with a little light and shadow, so the ones it passes don't show
/// through it.
fn lifted_row(
    row: gpui::Stateful<gpui::Div>,
    lift: f32,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    let fill = p
        .composer_background_opaque()
        .blend(p.foreground.opacity(0.07 * lift));
    let backdrop = p
        .window_glass
        .then(|| {
            crate::app::helpers::floating_glass_backdrop(
                gpui::Corners::all(px(8.0 * s)),
                fill,
                p.light,
            )
        })
        .flatten();
    row.when(backdrop.is_none(), |row| row.bg(fill))
        .children(backdrop)
        .border_color(p.border.blend(p.foreground.opacity(0.14 * lift)))
        .shadow(vec![
            gpui::BoxShadow::new(
                px(0.0),
                px(2.0 * s),
                gpui::black().opacity(if p.light { 0.14 } else { 0.4 } * lift),
            )
            .blur_radius(px(8.0 * s)),
        ])
}

/// The six-dot drag grip, also drawn by the Bot automations feed's channels in Manual order.
pub(crate) fn grip(p: &ChatAppearance) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0 * p.scale))
        .children((0..3).map(|_| {
            div()
                .flex()
                .gap(px(2.0 * p.scale))
                .children((0..2).map(|_| div().size(px(1.5 * p.scale)).rounded_full().bg(p.muted)))
        }))
        .into_any_element()
}

/// Something a queued message can do now: a button of its row and of its popup.
pub(super) struct QueueRowAction {
    pub(super) name: &'static str,
    pub(super) label: String,
    pub(super) icon: &'static str,
    pub(super) command: Value,
}

impl NativeChatView {
    /// What queued row `prompt` can do now, in its buttons' order. The popup's foot has the same
    /// ones (queued_prompt_panel.rs).
    pub(super) fn queue_row_actions(&self, prompt: &Value) -> Vec<QueueRowAction> {
        let id = text(prompt, "id");
        let can = |capability: &str| self.snapshot["queue"]["capabilities"][capability] == true;
        let blocked = self.snapshot["sendBlockedReason"].is_string();
        // A row on its way to the agent can't be changed any more, so it has no buttons.
        let busy = prompt["busy"] == true;
        let failed = prompt["state"] == "failed";
        let paused = prompt["paused"] == true;
        let on_card = self.snapshot["sendFailureCardPromptId"].as_str() == Some(id.as_str());
        let mut actions = Vec::new();
        let mut add = |shows: bool, name, label: String, icon, command| {
            if shows {
                actions.push(QueueRowAction {
                    name,
                    label,
                    icon,
                    command,
                });
            }
        };
        add(
            can("canRetry") && !busy && !blocked && failed && !on_card,
            "canRetry",
            "Retry".to_string(),
            "titlebar/refresh.svg",
            json!({"type":"retryQueue","promptId":id}),
        );
        add(
            can("canEdit") && !busy,
            "canEdit",
            "Edit".to_string(),
            "titlebar/pencil.svg",
            json!({"type":"removeQueue","promptId":id,"edit":true}),
        );
        // Pause / Resume sits before Send now (CDXC:SessionChat 2026-12-12 on
        // server/src/session_chat_queue.rs `deliverable_head`).
        let (label, icon) = if paused {
            ("Resume", "titlebar/player-play.svg")
        } else {
            ("Pause", "titlebar/player-pause.svg")
        };
        add(
            prompt["canPause"] == true,
            "pause",
            label.to_string(),
            icon,
            json!({"type":"pauseQueue","promptId":id,"paused":!paused}),
        );
        add(
            can("canSendNow") && !busy && !blocked,
            "canSendNow",
            "Send now".to_string(),
            "titlebar/arrow-up.svg",
            json!({"type":"sendQueue","promptId":id}),
        );
        // Taking queued suggestions out puts them back in the Inbox.
        let (label, icon) = match text(prompt, "removeLabel") {
            label if label.is_empty() => ("Delete".to_string(), "titlebar/trash.svg"),
            label => (ghostex_i18n::tr_sent(&label), "titlebar/arrow-back-up.svg"),
        };
        add(
            can("canRemove") && !busy,
            "canRemove",
            label,
            icon,
            json!({"type":"removeQueue","promptId":id}),
        );
        actions
    }

    fn queue_action(
        &self,
        id: String,
        label: impl Into<gpui::SharedString>,
        icon: &'static str,
        command: Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = label.into();
        div()
            .id(id)
            .size(px(24.0 * p.scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0 * p.scale))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label.clone()).build(window, cx)
            })
            .group("native-chat-queue-action")
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)))
            .on_click(cx.listener(move |this, _, _, cx| {
                // The row under it opens the message's popup on a click.
                cx.stop_propagation();
                // Its words go into the chat box, to be changed there.
                if command["edit"] == true && this.chat_menu_is_open(QUEUE_TRIGGER) {
                    this.close_pill_menu(cx);
                }
                this.invoke(command.clone(), cx)
            }))
            // CDXC:SessionChat 2026-09-24 WHY: a GPUI svg paints only with its OWN text color; it does not inherit the parent's, so without one these icons took up space and drew nothing.
            .child(
                gpui::svg()
                    .path(icon)
                    .size(px(14.0 * p.scale))
                    .text_color(p.muted)
                    .group_hover("native-chat-queue-action", |style| {
                        style.text_color(p.foreground)
                    }),
            )
            .into_any_element()
    }

    /// The queue as the core has it.
    fn queue_prompts(&self) -> &[Value] {
        self.snapshot["queue"]["prompts"]
            .as_array()
            .map_or(&[], Vec::as_slice)
    }

    /// Whether the button with the counts shows: there is more than the chat box's line shows.
    pub(super) fn queue_pill_shown(&self) -> bool {
        self.queue_prompts().iter().any(|row| row["next"] != true)
    }

    /// How much room the next message's line takes in the chat box.
    pub(super) fn queue_height(&self) -> f32 {
        if !self.queue_prompts().iter().any(|row| row["next"] == true) {
            return 0.0;
        }
        NEXT_LINE * ChatAppearance::current(&self.snapshot).scale + 1.0
    }

    /// The list's height (unscaled), or `None` once its button is gone, which closes it.
    pub(super) fn queue_menu_height(&self) -> Option<f32> {
        self.queue_pill_shown().then(|| {
            super::chat_pills::MENU_HEADER_HEIGHT
                + super::chat_pills::MENU_SECTION_GAP
                + self.queue_prompts().len().min(ROWS_SHOWN) as f32 * ROW_LINE
        })
    }

    /// How far one row is from the next, and the room between them in it.
    pub(super) fn queue_pitch(&self) -> (f32, f32) {
        let s = ChatAppearance::current(&self.snapshot).scale;
        (ROW_LINE * s, 0.0)
    }

    /// The button among the chat box's pills: a clock with what waits, a pause sign with what is
    /// paused, and in red what was not sent.
    pub(super) fn queue_pill(&self, p: &ChatAppearance, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.queue_pill_shown() {
            return None;
        }
        let s = p.scale;
        let counts = QueueCounts::of(self.queue_prompts());
        let open = self.chat_menu_is_open(QUEUE_TRIGGER);
        let measured = self.pill_bounds.cell(QUEUE_MENU);
        let words = counts.words();
        let tip = words.clone();
        let part = |icon: &'static str, count: usize, icon_color: gpui::Hsla, color: gpui::Hsla| {
            (count > 0).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0 * s))
                    .text_color(color)
                    .child(
                        gpui::svg()
                            .path(icon)
                            .size(px(14.0 * s))
                            .flex_shrink_0()
                            .text_color(icon_color),
                    )
                    .child(
                        div()
                            .font_features(gpui::FontFeatures(vec![("tnum".into(), 1)].into()))
                            .child(count.to_string()),
                    )
            })
        };
        Some(
            div()
                .id(QUEUE_TRIGGER)
                .relative()
                .tab_index(0)
                .role(gpui::Role::Button)
                .aria_label(words)
                .aria_expanded(open)
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(8.0 * s))
                .h(px(super::chat_pills::PILL_HEIGHT * s))
                .px(px(7.0 * s))
                .rounded(px(super::chat_pills::PILL_RADIUS * s))
                .border(px(s))
                .border_color(p.foreground.opacity(0.1))
                .text_size(px(13.0 * s))
                .line_height(px(19.0 * s))
                .whitespace_nowrap()
                .chat_cursor_pointer()
                .focus_visible(|style| style.border_color(p.ring))
                .when(open, |pill| pill.bg(p.foreground.opacity(0.08)))
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
                .children(part(
                    "titlebar/clock.svg",
                    counts.queued,
                    p.card_muted,
                    p.foreground,
                ))
                .children(part(
                    "titlebar/player-pause.svg",
                    counts.paused,
                    p.card_muted,
                    p.card_muted,
                ))
                .children(part(
                    "titlebar/alert-triangle.svg",
                    counts.failed,
                    failed_color(),
                    failed_color(),
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.toggle_queue_menu(window, cx);
                }))
                .child(
                    gpui::canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .inset(px(-s)),
                )
                .into_any_element(),
        )
    }

    /// The button's click: opens the list over the Inbox, as wide as the chat box, or closes it.
    fn toggle_queue_menu(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.chat_menu_toggled_shut(QUEUE_TRIGGER, cx) {
            return;
        }
        let Some(height) = self.queue_menu_height() else {
            return;
        };
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let pill = self.pill_bounds.cell(QUEUE_MENU).get();
        let (anchor, side) = if self.queue_pill_in_line {
            // No row of pills: the line is the box's top.
            let line = self.pill_bounds.cell(NEXT_LINE_BOUNDS).get();
            let anchor = gpui::Bounds::new(
                gpui::point(pill.left(), line.top() - px(1.0)),
                gpui::size(pill.size.width, px(1.0)),
            );
            (
                anchor,
                super::option_menu::MenuSide::Pill(line.dilate(px(1.0))),
            )
        } else {
            self.pill_menu_anchor(pill)
        };
        let width = match side {
            super::option_menu::MenuSide::Pill(within) => f32::from(within.size.width) / scale,
            _ => 520.0,
        };
        self.menu_side = Some(side);
        self.show_chat_menu(
            vec![json!({"pillMenu": {"id": QUEUE_MENU, "height": height}})],
            anchor,
            width,
            window,
            cx,
        );
        if let Some(menu) = &self.option_menu {
            menu.update(cx, |menu, _| menu.set_pill(QUEUE_TRIGGER));
        }
    }

    /// The top of the chat box under its pills: the message that goes out next. `pill` is the
    /// queue's button when the box has no row of pills for it, and keeps the line up without a
    /// next message.
    pub(super) fn render_next_queued(
        &self,
        pill: Option<AnyElement>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let next = self.queue_prompts().iter().find(|row| row["next"] == true);
        if next.is_none() && pill.is_none() {
            return None;
        }
        let s = p.scale;
        let measured = self.pill_bounds.cell(NEXT_LINE_BOUNDS);
        let within = self.composer_bounds.get();
        let line = div()
            .id("queue-next")
            .group("native-chat-queue-row")
            .relative()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .h(px(NEXT_LINE * s + 1.0))
            .border_b_1()
            .border_color(p.composer_border)
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .pl(px((super::composer_rows::PAD
                + super::composer_rows::TEXT_INSET)
                * s))
            .pr(px(super::composer_rows::PAD * s))
            .text_size(px(TEXT_SIZE * s))
            .line_height(px(TEXT_LINE * s))
            .text_color(p.foreground);
        let line = match next {
            Some(prompt) => {
                let key = format!("next:{}", text(prompt, "key"));
                let busy = prompt["busy"] == true || prompt["arriving"] == true;
                let reason = prompt["waitReason"].as_str().unwrap_or("").trim();
                let status = text(prompt, "nextStatus");
                line.when(Self::queue_row_opens(prompt), |line| {
                    let id = text(prompt, "id");
                    line.chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.04)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_queued_prompt_panel(&id, cx);
                        }))
                })
                .child(row_mark(
                    if busy {
                        "titlebar/loader2.svg"
                    } else {
                        "titlebar/clock.svg"
                    },
                    ghostex_i18n::tr("Next").to_string(),
                    p.muted,
                    p,
                ))
                .child(queued_text(&key, prompt, true, within, p))
                .children(picture_mark(&key, prompt, p))
                .when(!status.is_empty(), |line| {
                    line.child(wait_mark(
                        &key,
                        ghostex_i18n::tr_sent(&status),
                        ghostex_i18n::tr_sent(reason),
                        "titlebar/info-circle.svg",
                        within,
                        p,
                    ))
                })
                .child(self.queue_row_buttons(&key, prompt, false, true, p, cx))
            }
            None => line.child(div().flex_1()),
        };
        Some(
            line.children(pill)
                .child(
                    gpui::canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                )
                .into_any_element(),
        )
    }

    /// Whether a click opens the row's popup. A row gxserver has not answered for yet has no id to
    /// show it by; a suggestion's is known by the suggestion.
    fn queue_row_opens(prompt: &Value) -> bool {
        (prompt["suggestions"].as_array()).is_some_and(|list| !list.is_empty())
            || !text(prompt, "id")
                .starts_with(ghostex_gx_chat_core::composer::document::QUEUEING_PROMPT_ID_PREFIX)
    }

    /// The row's buttons, which take their room once it is hovered (`hovers`), or always (`stay`).
    fn queue_row_buttons(
        &self,
        key: &str,
        prompt: &Value,
        stay: bool,
        hovers: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        // CDXC:SessionChat 2026-09-22 WHY: the id is load-bearing. GPUI applies a group-hover refinement at LAYOUT time only from per-element hover state, which exists only for a div with an id; without one the `w_auto` never reaches layout and the buttons stay clipped at width 0 while the row is hovered.
        // CDXC:SessionChat 2026-09-24 DECISION: a row that could not be delivered keeps its controls on screen.
        let mut buttons = div()
            .id(format!("queue-actions:{key}"))
            .flex()
            .flex_shrink_0()
            .items_center()
            // A press on a button is never the start of a drag.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!stay, |this| {
                this.w_0()
                    .overflow_hidden()
                    .opacity(0.0)
                    .when(hovers, |this| {
                        this.group_hover("native-chat-queue-row", |style| {
                            style.w_auto().opacity(1.0)
                        })
                    })
            });
        for action in self.queue_row_actions(prompt) {
            buttons = buttons.child(self.queue_action(
                format!("queue-{}:{key}", action.name),
                action.label,
                action.icon,
                action.command,
                p,
                cx,
            ));
        }
        buttons.into_any_element()
    }

    /// The list: every message in its order, paused ones last, as gxserver keeps them.
    pub(super) fn queue_menu_body(
        &mut self,
        p: &ChatAppearance,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.queue_pill_shown() {
            return None;
        }
        self.settle_queue_rows(p, window, cx);
        let s = p.scale;
        let close = self
            .row_icon_button(
                "queue-close".to_string(),
                "titlebar/x.svg",
                ghostex_i18n::tr("Close"),
                "Queue",
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_pill_menu(cx);
            }))
            .into_any_element();
        let all_paused = self.queue_prompts().iter().all(|row| row["paused"] == true);
        let header = super::chat_pills::pill_menu_header(
            if all_paused {
                "titlebar/player-pause.svg"
            } else {
                "titlebar/clock.svg"
            },
            "Queue",
            String::new(),
            Some(close),
            p,
        );
        let drag = &self.queue_drag;
        let (pitch, gap) = self.queue_pitch();
        let mut over = None;
        let mut rows = Vec::new();
        for (slot, prompt) in self.queue_prompts().iter().enumerate() {
            let id = text(prompt, "id");
            let lifted = drag.lift(&id).is_some();
            let row = self.queue_menu_row(prompt, &id, p, cx);
            let home = slot as f32 * pitch;
            rows.push(match drag.place(&id) {
                // Drawn after the others, so it passes over them; its place in the list stays free.
                Some(y) if lifted => {
                    over = Some(row.absolute().left_0().right_0().top(px(y)));
                    div().h(px(pitch - gap)).flex_shrink_0().into_any_element()
                }
                Some(y) if y != home => row.relative().top(px(y - home)).into_any_element(),
                _ => row.into_any_element(),
            });
        }
        let list = div()
            .id("native-chat-queue")
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(px(TEXT_SIZE * s))
            .line_height(px(TEXT_LINE * s))
            .overflow_y_scroll()
            .track_scroll(drag.scroll())
            .children(rows)
            .children(over)
            .children(self.queue_drag_listeners(cx));
        Some(super::chat_pills::pill_menu_column(
            "chat-queue",
            "Queue",
            header,
            Some(list.into_any_element()),
            None,
            p,
        ))
    }

    /// One message of the list.
    fn queue_menu_row(
        &self,
        prompt: &Value,
        id: &str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        let drag = &self.queue_drag;
        let resting = !drag.running();
        // Its elements go by this: `id` changes when gxserver answers for a new row, and the
        // pointer may stand on its buttons then.
        let key = text(prompt, "key");
        let lift = drag.lift(id);
        let can_drag = self.queue_can_reorder();
        let moves = can_drag && Self::queue_row_moves(prompt);
        // gxserver has not answered for it yet; its buttons work, only its place is not known.
        let waits = prompt["busy"] == true || prompt["arriving"] == true;
        let failed = prompt["state"] == "failed";
        let paused = prompt["paused"] == true;
        let within = drag.scroll().bounds();
        let held = id.to_string();
        let opened = id.to_string();
        let grip = div()
            .id(format!("queue-grip:{key}"))
            .w(px(18.0 * s))
            .h(px(20.0 * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(moves, |this| this.cursor_grab())
            .when(!can_drag && !waits, |this| this.opacity(0.35))
            // The grip moves the row; a click on it opens nothing.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(if waits {
                gpui::svg()
                    .path("titlebar/loader2.svg")
                    .size(px(14.0 * s))
                    .text_color(p.muted)
                    .into_any_element()
            } else {
                grip(p)
            });
        let reason = prompt["waitReason"].as_str().unwrap_or("").trim();
        let state = if failed {
            // One wording for a message that did not go out (packages/gx-chat-core/src/composer/delivery_card.rs).
            let reason = match ghostex_gx_chat_core::composer::delivery_card::plain_reason(
                prompt["errorMessage"].as_str().unwrap_or(""),
            ) {
                reason if reason.is_empty() => "Not sent.".to_string(),
                reason => format!(
                    "{}. {}",
                    ghostex_i18n::tr("Not sent"),
                    ghostex_i18n::tr_sent(&reason)
                ),
            };
            Some(undelivered_info(&key, reason, within, failed_color(), s))
        } else if prompt["next"] == true {
            // Why it still waits stands on the chat box's own line.
            Some(
                row_mark(
                    "titlebar/clock.svg",
                    ghostex_i18n::tr("Next").to_string(),
                    p.foreground,
                    p,
                )
                .into_any_element(),
            )
        } else {
            // Why gxserver still holds the row, once it has waited about a minute.
            (!reason.is_empty()).then(|| {
                wait_mark(
                    &key,
                    ghostex_i18n::tr_sent(&text(prompt, "waitLabel")),
                    ghostex_i18n::tr_sent(reason),
                    if paused {
                        "titlebar/player-pause.svg"
                    } else {
                        "titlebar/clock.svg"
                    },
                    within,
                    p,
                )
            })
        };
        div()
            .id(format!("queued-prompt:{key}"))
            .group("native-chat-queue-row")
            .when(Self::queue_row_opens(prompt), |this| {
                this.chat_cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.queue_drag_dropped() {
                            this.close_pill_menu(cx);
                            this.open_queued_prompt_panel(&opened, cx)
                        }
                    }))
            })
            .when(moves, |this| {
                this.on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event, window, _| {
                        this.press_queue_row(held.clone(), event, window)
                    }),
                )
            })
            .h(px(ROW_LINE * s))
            .flex_shrink_0()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .pl(px(2.0 * s))
            .pr(px(6.0 * s))
            .rounded(px(8.0 * s))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(if paused { p.muted } else { p.foreground })
            .when(resting, |this| {
                this.hover(|style| style.bg(p.foreground.opacity(0.05)))
            })
            .when_some(lift, |this, lift| lifted_row(this, lift, p))
            .child(grip)
            .child(queued_text(&key, prompt, resting, within, p))
            .children(picture_mark(&key, prompt, p))
            .children(state)
            // A dragged row keeps the buttons it was taken with, wherever the pointer goes.
            .child(self.queue_row_buttons(&key, prompt, failed || lift.is_some(), resting, p, cx))
    }
}
