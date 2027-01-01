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
/// text. The status is now a small neutral chip at the row's right, a clock and gxserver's short
/// label (`waitLabel`, server/src/session_chat_queue_runtime/wait_reason.rs), and "the full text
/// on hovering on that status pill" is its tooltip, the same stock chat tooltip as the Not sent
/// info icon. Never accent-coloured. The phone draws the same chip (QueueList.tsx).
fn wait_chip(
    id: &str,
    label: String,
    reason: String,
    icon: &'static str,
    composer: gpui::Bounds<gpui::Pixels>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let (left, right, max_width) = row_tooltip_bounds(composer);
    div()
        .id(format!("queue-wait:{id}"))
        .aria_label(reason.clone())
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.0 * s))
        .h(px(18.0 * s))
        .px(px(7.0 * s))
        .mr(px(3.0 * s))
        .rounded(px(9.0 * s))
        .bg(p.foreground.opacity(0.06))
        .text_size(px(11.0 * s))
        .line_height(px(18.0 * s))
        .text_color(p.muted)
        .whitespace_nowrap()
        .managed_tooltip_with_placement(
            ManagedTooltipPlacement::BelowWithin { left, right },
            move |window, cx| {
                crate::app::screenshot_mode::tooltip(reason.clone())
                    .max_w(max_width)
                    .build(window, cx)
            },
        )
        .child(
            gpui::svg()
                .path(icon)
                .size(px(10.0 * s))
                .text_color(p.muted),
        )
        .child(label)
        .into_any_element()
}

/// CDXC:SessionChat 2026-11-25 DECISION:
/// User (Q4866, "line count"): a queued message of several lines showed only its first line. The
/// row keeps that one line and adds the core's "+N lines" (`moreLines`, gx-chat-core
/// `queue_row_more`) in the chip's dimmer grey, and hovering the message shows the whole of it
/// (`fullText`) in the same stock chat tooltip as the status chip. The phone shows it on a press
/// (QueueList.tsx).
fn queued_text(
    id: &str,
    preview: String,
    more_lines: String,
    full_text: String,
    busy: bool,
    tips: bool,
    composer: gpui::Bounds<gpui::Pixels>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let line = div()
        .id(format!("queue-text:{id}"))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(6.0 * s))
        .when(busy, |this| this.opacity(0.7))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .text_size(px(12.0 * s))
                .line_height(px(20.0 * s))
                .child(preview),
        );
    if full_text.is_empty() {
        return line.into_any_element();
    }
    let (left, right, max_width) = row_tooltip_bounds(composer);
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
                .text_size(px(11.0 * s))
                .line_height(px(18.0 * s))
                .text_color(p.muted.opacity(0.75))
                .child(more_lines),
        )
    })
    .into_any_element()
}

/// The row's picture chip: a picture icon and the count, in the status chip's neutral look; a
/// click on it opens the message's popup like the rest of the row (CDXC:SessionChat 2026-11-29 on
/// gx-chat-core `queue_row_pictures`).
fn picture_chip(id: &str, label: String, count: usize, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .id(format!("queue-pictures:{id}"))
        .aria_label(label.clone())
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.0 * s))
        .h(px(18.0 * s))
        .px(px(7.0 * s))
        .mr(px(3.0 * s))
        .rounded(px(9.0 * s))
        .bg(p.foreground.opacity(0.06))
        .text_size(px(11.0 * s))
        .line_height(px(18.0 * s))
        .text_color(p.muted)
        .whitespace_nowrap()
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(label.clone()).build(window, cx)
        })
        .child(
            gpui::svg()
                .path("titlebar/photo.svg")
                .size(px(11.0 * s))
                .text_color(p.muted),
        )
        .child(count.to_string())
        .into_any_element()
}

/// A row's line, the room between two, the room under the last, and the most they all take.
const ROW_LINE: f32 = 26.0;
const ROW_GAP: f32 = 4.0;
const QUEUE_FOOT: f32 = 6.0;
const QUEUE_MOST: f32 = 156.0;
/// The one line a folded queue is.
const FOLDED_LINE: f32 = 28.0;

/// CDXC:SessionChat 2026-12-30 DECISION:
/// User (Q3841): "Phone always folds, computer folds from 3". From three messages on, the queue is
/// one line that says how many wait, how many are paused and how many were not sent; a click opens
/// the rows under it and another folds them. The phone's opens in the keyboard's place
/// (apps/mobile/app, `useQueuePanel.ts`).
fn queue_folds(messages: usize) -> bool {
    messages >= 3
}

/// How strongly a paused row is drawn.
const PAUSED: f32 = 0.55;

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

    /// How much room `render_queue` takes in the chat box, with the gap under it.
    pub(super) fn queue_height(&self) -> f32 {
        let prompts = self.snapshot["queue"]["prompts"].as_array();
        let count = prompts.map_or(0, Vec::len);
        if count == 0 {
            return 0.0;
        }
        let (folds, gap) = (queue_folds(count), super::composer_rows::ROW_GAP);
        let line = if folds { FOLDED_LINE } else { 0.0 };
        let rows = count as f32;
        // A row has a border over and under its line.
        let all = rows * (ROW_LINE + ROW_GAP) - ROW_GAP + QUEUE_FOOT;
        let s = ChatAppearance::current(&self.snapshot).scale;
        if !self.queue_shows_rows(count) {
            return (line + gap) * s;
        }
        let between = if folds { ROW_GAP } else { 0.0 };
        (all * s + 2.0 * rows).min(QUEUE_MOST * s) + (line + between + gap) * s
    }

    /// Whether the rows show, under the line of a queue that folds or without one. A third message
    /// that arrives while a row is held or still glides folds the queue only after that.
    fn queue_shows_rows(&self, messages: usize) -> bool {
        !queue_folds(messages) || self.queue_open || self.queue_drag.in_hand()
    }

    /// The line of a queue that folds, open or not.
    fn queue_line(&self, prompts: &[Value], p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let open = self.queue_shows_rows(prompts.len());
        let count = |matches: fn(&Value) -> bool| prompts.iter().filter(|row| matches(row)).count();
        let failed = count(|row| row["state"] == "failed");
        let words = |template: &'static str, count: usize| {
            ghostex_i18n::tr_args(template, &[("count", &count.to_string())])
        };
        // CDXC:SessionChat 2027-01-01 DECISION:
        // User, of "5 queued 5 paused": "change this to say 5 paused instead of 5 queued 5 paused". Each message counts once: paused, not sent, or else queued.
        let queued = count(|row| row["paused"] != true && row["state"] != "failed");
        let paused = count(|row| row["paused"] == true && row["state"] != "failed");
        let queued = (queued > 0).then(|| words("{count} queued", queued));
        let paused = (paused > 0).then(|| words("{count} paused", paused));
        let failed = (failed > 0).then(|| words("{count} not sent", failed));
        // The first one leads in the text colour, and what was not sent stays red.
        let (lead, paused) = match queued {
            Some(queued) => (Some(queued), paused),
            None => (paused, None),
        };
        let label = (lead.iter().chain(&paused).chain(&failed))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        let icon = |path: &'static str| {
            gpui::svg()
                .path(path)
                .size(px(14.0 * s))
                .flex_shrink_0()
                .text_color(p.muted)
        };
        div()
            .id("native-chat-queue-line")
            .role(gpui::Role::Button)
            .aria_label(label)
            .aria_expanded(open)
            .h(px(FOLDED_LINE * s))
            .w_full()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(7.0 * s))
            .px(px(6.0 * s))
            .rounded(px(8.0 * s))
            .text_size(px(12.0 * s))
            .line_height(px(20.0 * s))
            .text_color(p.muted)
            .whitespace_nowrap()
            .hover(|style| style.bg(p.foreground.opacity(0.05)))
            .chat_cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.queue_open = !this.queue_open;
                cx.notify();
            }))
            .child(icon("titlebar/stack-push.svg"))
            .children(lead.map(|lead| div().text_color(p.foreground).child(lead)))
            .children(paused)
            .children(failed.map(|failed| div().text_color(gpui::rgb(0xef9999)).child(failed)))
            .child(div().flex_1())
            .child(icon(if open {
                "titlebar/chevron-up.svg"
            } else {
                "titlebar/chevron-down.svg"
            }))
            .into_any_element()
    }

    /// How far one row is from the next, and the room between them in it.
    pub(super) fn queue_pitch(&self) -> (f32, f32) {
        let s = ChatAppearance::current(&self.snapshot).scale;
        ((ROW_LINE + ROW_GAP) * s + 2.0, ROW_GAP * s)
    }

    pub(super) fn render_queue(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let prompts = self.snapshot["queue"]["prompts"].as_array()?;
        if prompts.is_empty() {
            return None;
        }
        let line = queue_folds(prompts.len()).then(|| self.queue_line(prompts, p, cx));
        if !self.queue_shows_rows(prompts.len()) {
            return line;
        }
        let can_drag = self.queue_can_reorder();
        let s = p.scale;
        // A held row and the ones that make room for it (queue_drag.rs).
        let drag = &self.queue_drag;
        let resting = !drag.running();
        let (pitch, gap) = self.queue_pitch();
        let mut over = None;
        let composer = self.composer_bounds.get();
        let mut rows = Vec::with_capacity(prompts.len());
        for (slot, prompt) in prompts.iter().enumerate() {
            let id = text(prompt, "id");
            // Its elements go by this: `id` changes when gxserver answers for a new row, and the
            // pointer may stand on its buttons then.
            let key = text(prompt, "key");
            let lift = drag.lift(&id);
            let moves = can_drag && Self::queue_row_moves(prompt);
            let busy = prompt["busy"] == true;
            // gxserver has not answered for it yet; its buttons work, only its place is not known.
            let arriving = prompt["arriving"] == true;
            let failed = prompt["state"] == "failed";
            let paused = prompt["paused"] == true;
            let preview = text(prompt, "preview");
            // CDXC:SessionChat 2026-09-22 WHY: the id is load-bearing. GPUI applies a group-hover refinement at LAYOUT time only from per-element hover state, which exists only for a div with an id; without one the `w_auto` never reaches layout and the buttons stay clipped at width 0 while the row is hovered.
            // CDXC:SessionChat 2026-09-24 DECISION: a row that could not be delivered keeps its controls on screen.
            let mut actions = div()
                .id(format!("queue-actions:{key}"))
                .flex()
                .flex_shrink_0()
                .items_center()
                // A press on a button is never the start of a drag.
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // A dragged row keeps the buttons it was taken with, wherever the pointer goes.
                .when(!failed && lift.is_none(), |this| {
                    this.w_0()
                        .overflow_hidden()
                        .opacity(0.0)
                        .when(resting, |this| {
                            this.group_hover("native-chat-queue-row", |style| {
                                style.w_auto().opacity(1.0)
                            })
                        })
                });
            for action in self.queue_row_actions(prompt) {
                actions = actions.child(self.queue_action(
                    format!("queue-{}:{key}", action.name),
                    action.label,
                    action.icon,
                    action.command,
                    p,
                    cx,
                ));
            }
            let failed_color = gpui::Hsla::from(gpui::rgb(0xef9999));
            let line = div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(4.0 * s))
                .min_h(px(ROW_LINE * s))
                // Over other rows only the words are dimmed, not what keeps those from showing.
                .when(paused && lift.is_some(), |this| this.opacity(PAUSED))
                .child(
                    div()
                        .id(format!("queue-grip:{key}"))
                        .w(px(18.0 * s))
                        .h(px(20.0 * s))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(moves, |this| this.cursor_grab())
                        .when(!can_drag && !busy && !arriving, |this| this.opacity(0.35))
                        // The grip moves the row; a click on it opens nothing.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(if busy || arriving {
                            gpui::svg()
                                .path("titlebar/loader2.svg")
                                .size(px(13.0 * s))
                                .text_color(p.muted)
                                .into_any_element()
                        } else {
                            grip(p)
                        }),
                )
                .child(queued_text(
                    &key,
                    preview,
                    text(prompt, "moreLines"),
                    text(prompt, "fullText"),
                    busy,
                    resting,
                    composer,
                    p,
                ))
                .when_some(
                    prompt["images"]
                        .as_array()
                        .map(Vec::len)
                        .filter(|count| *count > 0),
                    |this, count| {
                        this.child(picture_chip(&key, text(prompt, "picturesLabel"), count, p))
                    },
                )
                .when(failed, |this| {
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
                    this.child(undelivered_info(&key, reason, composer, failed_color, s))
                })
                // Why gxserver still holds the row, once it has waited about a minute.
                .when_some(
                    prompt["waitReason"]
                        .as_str()
                        .filter(|reason| !failed && !reason.trim().is_empty())
                        .map(str::to_string),
                    |this, reason| {
                        let label = text(prompt, "waitLabel");
                        let icon = if paused {
                            "titlebar/player-pause.svg"
                        } else {
                            "titlebar/clock.svg"
                        };
                        this.child(wait_chip(
                            &key,
                            ghostex_i18n::tr_sent(&label),
                            ghostex_i18n::tr_sent(&reason),
                            icon,
                            composer,
                            p,
                        ))
                    },
                )
                .child(actions);
            // A row gxserver has not answered for yet has no id to show it by; a suggestion's is
            // known by the suggestion.
            let suggested = (prompt["suggestions"].as_array()).is_some_and(|list| !list.is_empty());
            let opens = suggested
                || !id.starts_with(
                    ghostex_gx_chat_core::composer::document::QUEUEING_PROMPT_ID_PREFIX,
                );
            let opened = id.clone();
            let place = drag.place(&id);
            let row = div()
                .id(format!("queued-prompt:{key}"))
                .group("native-chat-queue-row")
                .when(opens, |this| {
                    this.chat_cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.queue_drag_dropped() {
                                this.open_queued_prompt_panel(&opened, cx)
                            }
                        }))
                })
                .when(moves, |this| {
                    this.on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, event, _, cx| {
                            this.press_queue_row(id.clone(), event, cx)
                        }),
                    )
                })
                .flex()
                .flex_col()
                .min_w_0()
                .pr(px(2.0 * s))
                .rounded(px(8.0 * s))
                .border_1()
                // Only the row's icon carries the failure's colour (CDXC:SessionChat 2026-11-13 on
                // `tone_tile`, tone_card.rs).
                .border_color(p.border.opacity(0.58))
                .text_color(p.muted)
                // A paused row reads as set aside; its chip says Paused.
                .when(paused, |this| {
                    this.border_dashed()
                        .when(lift.is_none(), |this| this.opacity(PAUSED))
                })
                .when(resting, |this| {
                    this.hover(|style| {
                        let style = style.bg(p.foreground.opacity(0.05));
                        if failed {
                            style
                        } else {
                            style.border_color(gpui::transparent_black())
                        }
                    })
                })
                .when_some(lift, |this, lift| lifted_row(this, lift, p))
                .child(line);
            let home = slot as f32 * pitch;
            rows.push(match place {
                // Drawn after the others, so it passes over them; its place in the list stays free.
                Some(y) if lift.is_some() => {
                    over = Some(row.absolute().left_0().right_0().top(px(y)));
                    div().h(px(pitch - gap)).flex_shrink_0().into_any_element()
                }
                Some(y) if y != home => row.relative().top(px(y - home)).into_any_element(),
                _ => row.into_any_element(),
            });
        }
        let list = div()
            .id("native-chat-queue")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP * s))
            .max_h(px(QUEUE_MOST * s))
            .pb(px(QUEUE_FOOT * s))
            .overflow_y_scroll()
            .track_scroll(drag.scroll())
            .children(rows)
            .children(over);
        let Some(line) = line else {
            return Some(list.into_any_element());
        };
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(ROW_GAP * s))
                .child(line)
                .child(list)
                .into_any_element(),
        )
    }
}
