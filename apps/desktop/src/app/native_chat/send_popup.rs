//! The Send button's popup: Send, Queue, Interrupt & Send and Compact & Send, each with its icon
//! and its key on the right, drawn over the chat box above the toolbar. A right-click on Send opens
//! it until a pick, a click elsewhere or Escape; the arrow keys and Enter pick from it too.
//!
//! CDXC:SessionChat 2026-12-26 DECISION:
//! User: "when i hover on the send key in the chat box i see the other ways to send please dont show this show a tooltip saying right click for more options and then that shows the other options for sending please". So pointing at Send only shows that tooltip (send_control.rs), and only while there is another way to send (`send_has_other_ways`). Supersedes the 2026-11-28 hover opening.
//!
//! CDXC:SessionChat 2026-11-28 DECISION:
//! User, of Send's right-click menu (Interrupt & Send, Compact & Send): "add queue as an option
//! here"; of its hover hint (Send, Queue, Compact & Send): "i dont see interrupt and send here";
//! then "combine these 2 into 1 modal please", and "make this new menu that appears on hover/right
//! click on send button appear over the chat box like [the menu] does, not outside of the chat box
//! pls". So it is one popup, drawn in the chat's own window over the chat box (as History's card
//! menu is, sent_history.rs) rather than as a menu window or a tooltip. Its rows come from one list
//! (`send_popup_rows`), so what it offers and the keys it names stay in step. From the mockup page
//! the user picked Send first (Send, Queue, Interrupt & Send, Compact & Send) and dimming a row
//! that does not apply right now rather than hiding it (Interrupt & Send with nothing to
//! interrupt), so the rows never move. A right-click opens it with an empty box too, every row
//! dimmed. Queue names Tab only while Settings > Chat > Tab to queue is on
//! (`keyboard::tab_queues`); off, it says Hold, since holding Send still queues. Option-click on
//! Send is still Compact & Send.

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, px, svg,
};

/// The popup's rows, as the chat's menus draw them (option_menu/render.rs `MenuMetrics::REGULAR`).
const PADDING: f32 = 6.0;
const ROW_GAP: f32 = 2.0;
const ROW_HEIGHT: f32 = 34.0;
const WIDTH: f32 = 240.0;

/// One row: what it says, its icon, its key, whether it can run now, and the `submit` mode it runs.
pub(super) struct SendPopupRow {
    pub(super) label: &'static str,
    pub(super) icon: &'static str,
    pub(super) keys: String,
    pub(super) enabled: bool,
    pub(super) mode: &'static str,
}

/// Whether the popup is open, and the row the arrow keys reached.
#[derive(Default)]
pub(crate) struct SendPopupState {
    open: bool,
    keyed: Option<usize>,
}

impl NativeChatView {
    /// The popup's rows, in order. The one list both the popup and its keys come from.
    pub(super) fn send_popup_rows(&self) -> Vec<SendPopupRow> {
        let chord = super::keyboard::chat_chord_label;
        let can_send = self.composer_ready
            && (!self.draft.trim().is_empty()
                || self.attachments_on_their_way()
                || self.draft_coordinator_mode);
        // The same rule as Tab (keyboard.rs `composer_key_down`) and holding Send.
        let has_content = !self.draft.trim().is_empty() || self.attachments_on_their_way();
        let can_queue = self.composer_ready
            && has_content
            && self.snapshot["queue"]["capabilities"]["canQueue"] == true;
        // CDXC:SessionChat 2026-12-30 DECISION:
        // User (Q3826): "Stash" puts what's in the box straight into the queue already paused, even
        // when the agent is free; hotkey is Shift+Tab unless Tab indents (`chatTabIndents`) is on,
        // in which case there is no default hotkey.
        let can_stash = self.composer_ready
            && has_content
            && self.snapshot["queue"]["capabilities"]["canStash"] == true;
        let working = self.snapshot["working"] == true;
        let queues = self.snapshot["sendWillQueue"] == true;
        let shortcut = chord(super::keyboard::send_shortcut());
        vec![
            SendPopupRow {
                label: if queues { "Send now" } else { "Send" },
                icon: "titlebar/arrow-up.svg",
                keys: if queues {
                    String::new()
                } else {
                    shortcut.clone()
                },
                enabled: can_send,
                mode: if queues { "sendNow" } else { "send" },
            },
            SendPopupRow {
                label: "Queue",
                icon: "titlebar/clock.svg",
                keys: if queues && super::keyboard::tab_queues() {
                    format!("{shortcut} / {}", chord("tab"))
                } else if queues {
                    shortcut
                } else if super::keyboard::tab_queues() {
                    chord("tab")
                } else {
                    "Hold".to_owned()
                },
                enabled: can_queue,
                mode: "queue",
            },
            SendPopupRow {
                // User, 2027-01-01: "let's change the feature to be called "Queue & Pause" in the
                // right click menu".
                label: "Queue & Pause",
                icon: "titlebar/player-pause.svg",
                keys: if super::keyboard::tab_indents() {
                    String::new()
                } else {
                    chord("shift+tab")
                },
                enabled: can_stash,
                mode: "stash",
            },
            SendPopupRow {
                label: "Interrupt & Send",
                icon: "titlebar/bolt.svg",
                keys: chord(super::keyboard::interrupt_send_shortcut()),
                enabled: can_send && !self.draft.trim().is_empty() && working,
                mode: "interrupt",
            },
            SendPopupRow {
                label: "Compact & Send",
                icon: "titlebar/arrows-diagonal-minimize.svg",
                keys: chord("alt+enter"),
                enabled: can_queue,
                mode: "compact",
            },
        ]
    }

    /// Whether something in the popup sends in another way than a click on Send does now.
    pub(super) fn send_has_other_ways(&self) -> bool {
        let click = if self.snapshot["sendWillQueue"] == true {
            "queue"
        } else {
            "send"
        };
        self.send_popup_rows()
            .iter()
            .any(|row| row.enabled && row.mode != click)
    }

    pub(super) fn send_popup_open(&self) -> bool {
        self.send_popup.open
    }

    /// Right-click on Send: opens the popup, and a second one closes it. The chat box takes the
    /// keyboard, so the arrow keys and Escape reach the popup (`send_popup_key_down`).
    pub(super) fn toggle_send_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_send_popup(cx) {
            return;
        }
        self.send_popup.open = true;
        self.focus_composer_from_hotkey(window, cx);
    }

    /// Closes the popup; true when it was open.
    pub(super) fn close_send_popup(&mut self, cx: &mut Context<Self>) -> bool {
        self.send_popup.keyed = None;
        if !std::mem::take(&mut self.send_popup.open) {
            return false;
        }
        cx.notify();
        true
    }

    /// The open popup's keys, ahead of the chat box's own: the arrows step over the rows that can
    /// run, Enter runs the one they reached, and Escape closes the popup before it would do
    /// anything else (interrupt the agent, deny an approval). Before an arrow is pressed Enter
    /// stays the chat box's own, as do the shortcuts the rows name.
    pub(super) fn send_popup_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.send_popup.open {
            return false;
        }
        // Send turned into Stop under the popup, which is no longer drawn.
        if self.send_is_stop() {
            self.close_send_popup(cx);
            return false;
        }
        if event.keystroke.modifiers.modified() {
            return false;
        }
        let rows = self.send_popup_rows();
        let step = match event.keystroke.key.as_str() {
            "escape" => return self.close_send_popup(cx),
            "down" => 1,
            "up" => rows.len() - 1,
            "enter" => {
                let Some(row) = self.send_popup.keyed.and_then(|index| rows.get(index)) else {
                    return false;
                };
                if row.enabled && !event.is_held {
                    self.close_send_popup(cx);
                    self.submit(row.mode, window, cx);
                }
                return true;
            }
            _ => return false,
        };
        let mut index = self
            .send_popup
            .keyed
            .unwrap_or(if step == 1 { rows.len() - 1 } else { 0 });
        for _ in 0..rows.len() {
            index = (index + step) % rows.len();
            if rows[index].enabled {
                self.send_popup.keyed = Some(index);
                cx.notify();
                break;
            }
        }
        true
    }

    /// The popup, hung from the top right of Send (its parent draws this at Send's corner), over
    /// the chat box and unclipped by it.
    pub(super) fn render_send_popup(&self, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let glass = super::option_menu::ChatMenuGlass::in_window(p);
        let rows: Vec<AnyElement> = self
            .send_popup_rows()
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let enabled = row.enabled;
                let keyed = enabled && self.send_popup.keyed == Some(index);
                let mode = row.mode;
                div()
                    .id(SharedString::from(format!("chat-send-popup:{mode}")))
                    .role(gpui::Role::MenuItem)
                    .aria_label(row.label)
                    .flex_shrink_0()
                    .w_full()
                    .h(px(ROW_HEIGHT * s))
                    .px(px(10.0 * s))
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .rounded(px(6.0 * s))
                    .whitespace_nowrap()
                    .opacity(if enabled { 1.0 } else { 0.42 })
                    .when(keyed, |row| row.bg(glass.hover))
                    .when(enabled, |row| {
                        let hover = glass.hover;
                        row.hover(move |style| style.bg(hover))
                            .chat_cursor_pointer()
                            .on_click(cx.listener(move |chat, _, window, cx| {
                                cx.stop_propagation();
                                chat.close_send_popup(cx);
                                chat.submit(mode, window, cx);
                            }))
                    })
                    .child(
                        svg()
                            .path(row.icon)
                            .flex_shrink_0()
                            .size(px(14.0 * s))
                            .text_color(glass.ink),
                    )
                    .child(div().flex_1().min_w_0().child(row.label))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.0 * s))
                            .text_color(glass.ink.opacity(0.58))
                            .child(row.keys),
                    )
                    .into_any_element()
            })
            .collect();
        let popup = div()
            .id("chat-send-popup")
            .role(gpui::Role::Menu)
            .aria_label("Send")
            .w(px(WIDTH * s))
            .flex()
            .flex_col()
            .gap(px(ROW_GAP * s))
            .p(px(PADDING * s))
            .rounded(glass.radius)
            .border_1()
            .border_color(glass.edge)
            // Opaque, as every card drawn over the chat's own content is: the draft sits under it.
            .bg(p.over_content_fill(p.menu_opaque().alpha(1.0)))
            .text_color(glass.ink)
            .text_size(px(13.0 * s))
            .line_height(px(18.2 * s))
            .occlude()
            .on_mouse_down_out(cx.listener(|chat, event: &gpui::MouseDownEvent, _, cx| {
                // Send's own presses decide for themselves (a right-click toggles it).
                let send = chat.composer_button_bounds.send.get();
                if !send.contains(&event.position) {
                    chat.close_send_popup(cx);
                }
            }))
            .children(rows);
        div()
            .absolute()
            .top(px(-8.0 * s))
            .right(px(0.0))
            .size_0()
            .child(
                deferred(
                    anchored()
                        .anchor(gpui::Anchor::BottomRight)
                        .snap_to_window_with_margin(px(8.0 * s))
                        .child(popup),
                )
                .with_priority(1),
            )
            .into_any_element()
    }
}
