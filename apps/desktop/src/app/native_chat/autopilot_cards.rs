//! Autopilot in the chat (gx-chat-core `extras/autopilot_card.rs`, `transcript/autopilot_runs.rs`):
//! the line at the bottom of the card it is looking at, with "Leave it", and the row of what it
//! did: a title with the time, the reason under it and "Turn off" with its menu; a run of several
//! opens to a row each. This file owns only their GPUI layout.

use super::cards::{SINGLE_LINE_CARD, card_hover_fill};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

const MENU_TRIGGER: &str = "autopilot-row-menu";
/// The size of the words under a title.
const SMALL: f32 = 12.5;

/// One line of the words Autopilot adds to a card.
const LINE_HEIGHT: f32 = 20.0;

/// A row's glyph: the plane for what Autopilot did, the block for what it declined or left.
fn row_icon(icon: &str) -> &'static str {
    if icon == "block" {
        "titlebar/ban.svg"
    } else {
        "titlebar/plane.svg"
    }
}

impl NativeChatView {
    /// A quiet button of these cards: the card's muted text on the neutral hover, never accent.
    fn autopilot_quiet_button(
        &self,
        id: String,
        label: &str,
        command: Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        div()
            .id(SharedString::from(id))
            .role(gpui::Role::Button)
            .aria_label(label.to_string())
            .flex_shrink_0()
            .px(px(8.0 * s))
            .py(px(3.0 * s))
            .rounded(px(6.0 * s))
            .bg(p.foreground.opacity(if p.light { 0.05 } else { 0.06 }))
            .text_size(px(12.5 * s))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.foreground.opacity(0.85))
            .whitespace_nowrap()
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(if p.light { 0.09 } else { 0.11 })))
            .child(label.to_string())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.handle_action(
                    &super::actions::NativeChatAction {
                        command: command.clone(),
                    },
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }

    /// Whether Autopilot has a line for this card (`{ text, leave }`).
    pub(super) fn has_autopilot_line(line: &Value) -> bool {
        !text(line, "text").is_empty()
    }

    /// Autopilot's line at the bottom of the card it is looking at (`{ text, leave }`), with the
    /// card's own `buttons` after "Leave it" on its right end, or nothing when it says nothing
    /// about this card. Long words wrap on the left while the buttons stay together on the right;
    /// on a card too narrow for both, the buttons drop under the words, still one right-aligned
    /// row.
    ///
    /// CDXC:Autopilot 2026-12-05 DECISION:
    /// User, of the cards with Autopilot's line (round 3, their pictures of the won't-run card and the relayed card: "these are ugly"): the card's buttons go on the Autopilot line's row, right aligned, `[plane  Autopilot is asking its supervisor.  ...  Leave it  Allow  Deny]`, with no separate row of Allow / Deny under the line. The phone matches where its card has buttons (AutopilotLine.tsx).
    pub(super) fn autopilot_card_line(
        &self,
        scope: &str,
        line: &Value,
        buttons: Vec<AnyElement>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let words = text(line, "text");
        if words.is_empty() {
            return None;
        }
        let s = p.scale;
        let leave = line["leave"].is_object().then(|| {
            let id = format!("autopilot-leave:{scope}");
            let label = text(&line["leave"], "label");
            let command = line["leave"]["command"].clone();
            if buttons.is_empty() {
                return self.autopilot_quiet_button(id, &label, command, p, cx);
            }
            // Beside the card's own buttons it wears their shape, so the row reads as one.
            self.tone_button(
                SharedString::from(id),
                &label,
                None,
                super::tone_card::ToneButton::Secondary,
                None,
                false,
                p,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.handle_action(
                    &super::actions::NativeChatAction {
                        command: command.clone(),
                    },
                    window,
                    cx,
                );
            }))
            .into_any_element()
        });
        let actions: Vec<AnyElement> = leave.into_iter().chain(buttons).collect();
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(12.0 * s))
                .gap_y(px(6.0 * s))
                .pt(px(6.0 * s))
                .child(
                    // Its least room before the buttons drop under it.
                    div()
                        .flex_grow(1.0)
                        .flex_shrink(1.0)
                        .flex_basis(px(200.0 * s))
                        .min_w_0()
                        .flex()
                        .items_start()
                        .gap(px(8.0 * s))
                        // Beside the first line, however many the words take.
                        .child(
                            div()
                                .flex_shrink_0()
                                .h(px(LINE_HEIGHT * s))
                                .flex()
                                .items_center()
                                .child(
                                    gpui::svg()
                                        .path("titlebar/plane.svg")
                                        .size(px(13.0 * s))
                                        .text_color(p.card_muted),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(px(12.5 * s))
                                .line_height(px(LINE_HEIGHT * s))
                                .text_color(p.card_muted)
                                .child(words),
                        ),
                )
                .when(!actions.is_empty(), |row| {
                    // One row at the right end, never wider than the card: many long choices
                    // (a relayed card's) wrap onto more rows, still right aligned.
                    row.child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .ml_auto()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .items_center()
                            .gap(px(6.0 * s))
                            .children(actions),
                    )
                })
                .into_any_element(),
        )
    }

    /// The row's menu (`actions`), under `title` where no button names it.
    fn autopilot_menu_rows(card: &Value, title: Option<String>) -> Vec<Value> {
        let actions = card["actions"].as_array().into_iter().flatten();
        title
            .map(|title| json!({ "heading": true, "label": title }))
            .into_iter()
            .chain(actions.map(|action| {
                if action["separator"] == true {
                    return action.clone();
                }
                json!({
                    "label": action["label"],
                    "iconPath": match action["icon"].as_str() {
                        Some("settings") => "titlebar/settings.svg",
                        Some("message") => "titlebar/message-circle.svg",
                        _ => "titlebar/plane.svg",
                    },
                    "command": action["command"],
                })
            }))
            .collect()
    }

    /// "Turn off", which opens the row's menu, or "Turn on". The chat's newest row always shows
    /// it, an older one while the pointer is on the row or the keyboard is on the button.
    fn autopilot_switch_button(
        &self,
        key: &str,
        group: SharedString,
        card: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let button = &card["button"];
        let label = text(button, "label");
        if label.is_empty() {
            return None;
        }
        let s = p.scale;
        let command = button["command"]
            .is_object()
            .then(|| button["command"].clone());
        let opens_menu = command.is_none();
        let menu = Self::autopilot_menu_rows(card, None);
        let (fill, ring) = (p.foreground, p.ring);
        Some(
            div()
                .id(SharedString::from(format!("{key}:switch")))
                .role(gpui::Role::Button)
                .aria_label(format!("{label} Autopilot"))
                .tab_index(0)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(3.0 * s))
                .px(px(6.0 * s))
                .py(px(1.0 * s))
                .rounded(px(5.0 * s))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_size(px(SMALL * s))
                .text_color(p.card_muted)
                .whitespace_nowrap()
                .chat_cursor_pointer()
                .when(card["newest"] != true, |button| {
                    button
                        .opacity(0.0)
                        .group_hover(group, |style| style.opacity(1.0))
                })
                .focus_visible(move |style| style.opacity(1.0).border_color(ring))
                .hover(move |style| style.bg(fill.opacity(0.08)))
                .child(label)
                .when(opens_menu, |button| {
                    button.child(
                        gpui::svg()
                            .path("titlebar/chevron-down.svg")
                            .size(px(12.0 * s))
                            .text_color(p.muted),
                    )
                })
                .on_click(
                    cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        if let Some(command) = &command {
                            chat.handle_action(
                                &super::actions::NativeChatAction {
                                    command: command.clone(),
                                },
                                window,
                                cx,
                            );
                        } else {
                            chat.menu_toggle.arm(MENU_TRIGGER);
                            chat.show_page_card_menu(menu.clone(), event.position(), window, cx);
                        }
                    }),
                )
                .into_any_element(),
        )
    }

    /// What Autopilot did: the one-line card's shape (no chevron, the time muted on the right)
    /// with the reason under its title. A run of several opens on a click to a row each.
    pub(super) fn autopilot_run_card(
        &self,
        id: &str,
        card: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let shape = &*SINGLE_LINE_CARD;
        let key = format!("autopilot-run:{id}");
        let group = SharedString::from(format!("{key}:group"));
        let rows: Vec<Value> = card["rows"].as_array().cloned().unwrap_or_default();
        let opens = rows.len() > 1;
        let expanded = opens && self.expanded.contains(&key);
        let motion = self.disclosure_frame(&key, expanded, cx);
        // One action wears its own glyph; a run of them the plane.
        let (glyph, full_title) = match rows.as_slice() {
            [one] => (row_icon(&text(one, "icon")), text(one, "fullTitle")),
            _ => ("titlebar/plane.svg", String::new()),
        };
        // Open, the list says it.
        let under = if expanded {
            String::new()
        } else {
            text(card, "under")
        };
        let time = |words: String| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME * s))
                .text_color(p.muted)
                .child(words)
        };
        // A command's title may cut it: the whole of it is the title's tooltip.
        let titled = |title: gpui::Div, id: String, full: String| {
            if full.is_empty() {
                return title.into_any_element();
            }
            title
                .id(SharedString::from(id))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(full.clone()).build(window, cx)
                })
                .into_any_element()
        };
        let small = |words: String| {
            div()
                .min_w_0()
                .text_size(px(SMALL * s))
                .text_color(p.muted)
                .child(words)
        };
        // In a narrow chat the button and the time go under the title instead of cutting it.
        let top = div()
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .min_w_0()
            .child(shape.tile(glyph, p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(10.0 * s))
                    .child(titled(
                        shape
                            .title(
                                div()
                                    .flex_1()
                                    .min_w(px(170.0 * s))
                                    .whitespace_normal()
                                    .line_clamp(3),
                                p,
                            )
                            .text_color(p.foreground)
                            .child(text(card, "title")),
                        format!("{key}:title"),
                        full_title,
                    ))
                    .child(
                        div()
                            .ml_auto()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(10.0 * s))
                            .children(self.autopilot_switch_button(
                                &key,
                                group.clone(),
                                card,
                                p,
                                cx,
                            ))
                            .child(time(text(card, "time"))),
                    ),
            );
        let hover = card_hover_fill(p);
        let toggle = key.clone();
        let menu = Self::autopilot_menu_rows(card, Some(text(card, "actionsTitle")));
        let header = div()
            .id(SharedString::from(format!("{key}:row")))
            .group(group)
            .flex_shrink_0()
            .px(px(shape.padding_x * s))
            .min_w_0()
            .flex()
            .flex_col()
            .map(|header| {
                if under.is_empty() {
                    return header
                        .min_h(px(shape.header_height(s)))
                        .justify_center()
                        .child(top);
                }
                let line = small(under).pl(px((shape.tile_size() + 10.0) * s));
                header
                    .py(px(6.0 * s))
                    .gap(px(1.0 * s))
                    .child(top)
                    .child(if opens {
                        line.truncate()
                    } else {
                        line.whitespace_normal()
                    })
            })
            .aria_label(text(card, "title"))
            .map(|header| super::cards::header_corners(header, p))
            .hover(move |style| style.bg(hover))
            .when(opens, |header| {
                let row = self.current_disclosure_row();
                header
                    .role(gpui::Role::Button)
                    .aria_expanded(expanded)
                    .chat_cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_marker_disclosure(toggle.clone(), expanded, row, cx)
                    }))
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    chat.show_page_card_menu(menu.clone(), event.position, window, cx);
                }),
            );
        let opened = (expanded || motion.is_some()).then(|| {
            let list = rows.iter().enumerate().map(|(index, row)| {
                let why = text(row, "why");
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0 * s))
                    .min_w_0()
                    .child(
                        gpui::svg()
                            .path(row_icon(&text(row, "icon")))
                            .size(px(14.0 * s))
                            .mt(px(2.0 * s))
                            .flex_shrink_0()
                            .text_color(p.card_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(titled(
                                div()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .line_clamp(3)
                                    .text_size(px(13.5 * s))
                                    .text_color(p.foreground)
                                    .child(text(row, "title")),
                                format!("{key}:title:{index}"),
                                text(row, "fullTitle"),
                            ))
                            .when(!why.is_empty(), |words| {
                                words.child(small(why).whitespace_normal())
                            }),
                    )
                    .child(time(text(row, "time")))
            });
            let shared = text(card, "sharedWhy");
            let body = div()
                .px(px(12.0 * s))
                .py(px(8.0 * s))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.0 * s))
                .children(list)
                .when(!shared.is_empty(), |body| {
                    body.child(small(shared).whitespace_normal())
                })
                .into_any_element();
            let body = self.card_fold_body(&key, body, p, cx);
            self.disclosure_body_motion(&key, motion, 0.0, body)
        });
        shape
            .shell(div(), p)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .child(header)
            .children(opened)
            .into_any_element()
    }
}
