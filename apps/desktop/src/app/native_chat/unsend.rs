//! Unsend in the chat: the three dots, the arrow and the countdown beside a message that still
//! waits to leave, and the keys for them, named under it. Queue and Queue & Pause are in the three
//! dots' menu, and the pointer on any of it holds the countdown (unsend_hold.rs). The waiting
//! itself is the chat core's (packages/gx-chat-core/src/composer/unsend.rs, with the user's words).
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User: "we need to show the hotkey to unsend the sent message somehow on screen easily no in the
//! tooltip" and "i dont like the order of the buttons". Picked on the Live page: "A line under the
//! message" (both keys in words, beside the time) and the order dots, Unsend, countdown, with the
//! countdown beside the message.
//! SEE-ALSO: apps/mobile/app/src/chat/native/transcript/UnsendControls.tsx draws the same buttons
//! (no keys on the phone).

use super::{
    appearance::ChatAppearance, state::NativeChatView, transcript::text, unsend_hold::held_ms,
};
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::native_modal_kit::part_mark_has_keyboard;
use ghostex_gx_chat_core::transcript::chat_look::UserStyle;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, RenderOnce, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, point, px, svg,
};
use serde_json::{Value, json};

/// The three dots' menu item, handled by the app (session_chat/host_actions.rs, and the web
/// build's chat_host.rs), which owns the settings.
pub(crate) const TURN_OFF_HOST_ACTION: &str = "turnOffUnsend";
pub(super) const MENU_TRIGGER: &str = "chat-unsend-menu";
const HOTKEY: &str = "unsendMessage";
const SEND_NOW_HOTKEY: &str = "sendWaitingNow";
/// The hover group of each button here, for the glyph inside it.
const GROUP: &str = "native-chat-unsend";
/// Marks these buttons for the keyboard (`presses_control`).
pub(super) const KEY_CONTEXT: &str = "NativeChatUnsend";
/// What keeps the countdown, which sends, apart from Unsend beside it.
const APART: f32 = 5.0;

/// How long a message sent from this chat box waits, in ms; 0 while Unsend is off.
pub(super) fn wait_ms() -> u64 {
    crate::app::gx_chat::unsend_wait_ms()
}

/// The countdown: a full circle that empties clockwise with the seconds left in it. Under the
/// pointer, or with the keyboard on it (`focused`), Send's up arrow takes the number's place while
/// the circle goes on. It reads the clock where it paints, so a frame that comes late still draws
/// the right time. `held` is what is left while it stands still.
fn countdown(
    due_ms: f64,
    wait_ms: f64,
    held: Option<f64>,
    focused: bool,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let (track, color) = (p.border, p.muted);
    let ring = move |left: f32| {
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let stroke = 1.5 * s;
                let radius = (bounds.size.width.as_f32() - stroke) / 2.0;
                let center = bounds.center();
                let mut arc = |share: f32, color: gpui::Hsla| {
                    // Two arcs at most: one arc cannot say a whole turn.
                    let at = |turn: f32| {
                        let angle = (turn - 0.25) * std::f32::consts::TAU;
                        point(
                            center.x + px(radius * angle.cos()),
                            center.y + px(radius * angle.sin()),
                        )
                    };
                    let mut path = PathBuilder::stroke(px(stroke));
                    let from = 1.0 - share;
                    path.move_to(at(from));
                    let mut next = from;
                    while next < 1.0 {
                        next = (next + 0.45).min(1.0);
                        path.arc_to(
                            point(px(radius), px(radius)),
                            px(0.0),
                            false,
                            true,
                            at(next),
                        );
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                };
                arc(1.0, track);
                if left > 0.01 {
                    arc(left, color);
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    };
    let reduce_motion = crate::app::helpers::gpui_macos_reduce_motion_enabled();
    let face = move |element: Div, left: f64| {
        let seconds = (left / 1_000.0).ceil().max(1.0);
        let share = if reduce_motion {
            seconds * 1_000.0 / wait_ms.max(1.0)
        } else {
            left / wait_ms.max(1.0)
        };
        element
            .child(ring(share.clamp(0.0, 1.0) as f32))
            .when(!focused, |element| {
                element.child(
                    div()
                        .group_hover(GROUP, |style| style.opacity(0.0))
                        .child(format!("{seconds:.0}")),
                )
            })
    };
    let dial = div()
        .relative()
        .size(px(20.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .path("titlebar/arrow-up.svg")
                .absolute()
                .inset(px(3.5 * s))
                .size(px(13.0 * s))
                .text_color(p.foreground)
                .opacity(if focused { 1.0 } else { 0.0 })
                .group_hover(GROUP, |style| style.opacity(1.0)),
        )
        .text_size(px(11.0 * s))
        .line_height(px(12.0 * s));
    if let Some(left) = held {
        return face(dial, left).into_any_element();
    }
    dial.with_throttled_animation(
        "unsend-countdown",
        std::time::Duration::from_secs(1),
        move |element, _| {
            let left = (due_ms - crate::app::gx_chat::now_millis() as f64).max(0.0);
            face(element, left)
        },
    )
    .counting_down(std::time::Duration::from_millis(
        (due_ms - crate::app::gx_chat::now_millis() as f64).max(0.0) as u64,
    ))
    .into_any_element()
}

/// The countdown as a button that sends the message now. An element of its own, because its arrow
/// shows for the keyboard too and only an element knows whether it has the focus.
#[derive(IntoElement)]
struct SendNowTimer {
    button: Stateful<Div>,
    id: String,
    due_ms: f64,
    wait_ms: f64,
    held_ms: Option<f64>,
    p: ChatAppearance,
}

impl RenderOnce for SendNowTimer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state(
                format!("unsend-send-now-focus:{}", self.id),
                cx,
                |window, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.on_focus_in(&focus, window, |_, _, cx| cx.notify())
                        .detach();
                    cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify())
                        .detach();
                    focus
                },
            )
            .read(cx)
            .clone();
        let focused = focus.is_focused(window) && window.last_input_was_keyboard();
        self.button.track_focus(&focus).child(countdown(
            self.due_ms,
            self.wait_ms,
            self.held_ms,
            focused,
            &self.p,
        ))
    }
}

impl NativeChatView {
    /// The waiting message `id` in the chat core's `unsending`.
    pub(super) fn unsending(&self, id: &str) -> Option<&Value> {
        self.snapshot["unsending"]
            .as_array()?
            .iter()
            .find(|waiting| waiting["id"] == id)
    }

    fn has_unsending(&self) -> bool {
        self.snapshot["unsending"]
            .as_array()
            .is_some_and(|waiting| !waiting.is_empty())
    }

    /// Beside a message that waits out its Unsend: the three dots, the arrow and, next to the
    /// message, the countdown (a click sends it now). A bubble at the left has them on its right,
    /// so there the order is mirrored. While its picture uploads, the caller's `spinner` stands in
    /// the countdown's place. Answers its width too (`delivery_indicator`).
    pub(super) fn unsend_indicator(
        &self,
        message: &Value,
        spinner: impl FnOnce() -> Option<AnyElement>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<(AnyElement, f32)> {
        let id = text(message, "id");
        let waiting = self.unsending(&id).filter(|_| !self.in_subagent)?;
        let s = p.scale;
        let button = |name: &str, label: &'static str| {
            div()
                .id(gpui::SharedString::from(format!("{name}:{id}")))
                .group(GROUP)
                .key_context(KEY_CONTEXT)
                .role(gpui::Role::Button)
                .aria_label(ghostex_i18n::tr(label))
                .tab_index(0)
                .size(px(24.0 * s))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0 * s))
                .text_color(p.muted)
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.border.opacity(0.4)))
        };
        // The arrow stands out: there are only seconds to find it.
        let icon = |path: &'static str, size: f32, color: gpui::Hsla| {
            svg()
                .path(path)
                .size(px(size * s))
                .text_color(color)
                .group_hover(GROUP, |style| style.text_color(p.foreground))
        };
        let taken = id.clone();
        let arrow = button("unsend", "Unsend")
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip(unsend_tooltip()).build(window, cx)
            })
            .child(icon("titlebar/arrow-back-up.svg", 15.0, p.foreground))
            .on_click(cx.listener(move |chat, _, _, cx| {
                chat.invoke(json!({"type":"unsend","messageId":taken}), cx);
            }));
        let sent = id.clone();
        let last = if waiting["attaching"] == true {
            spinner()
        } else {
            Some(
                SendNowTimer {
                    button: button("unsend-send-now", "Send now")
                        .tooltip(|window, cx| {
                            crate::app::screenshot_mode::tooltip("Send now").build(window, cx)
                        })
                        .on_click(cx.listener(move |chat, _, _, cx| {
                            chat.invoke(json!({"type":"sendWaitingNow","messageId":sent}), cx);
                        })),
                    id: id.clone(),
                    due_ms: waiting["dueMs"].as_f64().unwrap_or(0.0),
                    wait_ms: waiting["waitMs"].as_f64().unwrap_or(0.0),
                    held_ms: held_ms(waiting),
                    p: p.clone(),
                }
                .into_any_element(),
            )
        };
        let width = if last.is_some() { 78.0 + APART } else { 50.0 };
        let menu_of = id.clone();
        let more = button("unsend-more", "More actions")
            .child(icon("titlebar/dots.svg", 13.0, p.muted))
            .on_click(
                cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if chat.chat_menu_toggled_shut(MENU_TRIGGER, cx) {
                        return;
                    }
                    // Opened with the keyboard, no pointer holds the countdown yet.
                    chat.message_menu = Some(menu_of.clone());
                    chat.hold_unsend(&menu_of, cx);
                    let rows = chat.unsend_menu_rows(&menu_of);
                    let in_main = chat
                        .open_main_window(cx)
                        .is_none_or(|main| main == window.window_handle());
                    if in_main {
                        chat.show_chat_menu_at(rows, event.position(), 200.0, window, cx);
                    } else {
                        chat.show_chat_menu_in_window_at(rows, event.position(), 200.0, window, cx);
                    }
                }),
            );
        let mirrored = p.left_aligned() && p.chat_look.user_style == UserStyle::Default;
        let row = div().flex().items_center().gap(px(2.0 * s));
        let row = if mirrored {
            row.children(last.map(|last| div().mr(px(APART * s)).child(last)))
                .child(arrow)
                .child(more)
        } else {
            row.child(more)
                .child(arrow)
                .children(last.map(|last| div().ml(px(APART * s)).child(last)))
        };
        Some((self.holds_unsend(&id, "buttons", row, cx), width))
    }

    /// The three dots' menu: Queue and Queue & Pause first, each where the message can go there, with
    /// the icons they have in Send's popup (send_popup.rs).
    fn unsend_menu_rows(&self, id: &str) -> Vec<Value> {
        let waiting = self.unsending(id).unwrap_or(&Value::Null);
        let mut rows = Vec::new();
        if waiting["canQueue"] == true {
            rows.push(json!({
                "label": "Queue",
                "iconPath": "titlebar/clock.svg",
                "command": {"type":"queueWaiting","messageId":id},
            }));
        }
        if waiting["canQueuePaused"] == true {
            rows.push(json!({
                "label": "Queue & Pause",
                "iconPath": "titlebar/player-pause.svg",
                "command": {"type":"queueWaiting","messageId":id,"paused":true},
            }));
        }
        if !rows.is_empty() {
            rows.push(json!({"separator": true}));
        }
        rows.push(json!({
            "label": "Turn off Unsend",
            "iconPath": "titlebar/circle-off.svg",
            "command": {"type":"host","action":TURN_OFF_HOST_ACTION},
        }));
        rows
    }

    /// [`Self::unsend_indicator`] for answers from the chat box, drawn as a card as wide as the chat
    /// (page_answers.rs): under the card, or under the line it is folded to in Quiet View.
    pub(super) fn answers_unsend_line(
        &self,
        message: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (indicator, _) = self.unsend_indicator(message, || None, p, cx)?;
        let keys = self.unsend_keys(&text(message, "id"), p);
        Some(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(4.0 * p.scale))
                .when(p.left_aligned(), |line| line.items_start())
                .when(!p.left_aligned(), |line| line.items_end())
                .child(indicator)
                .children(keys)
                .into_any_element(),
        )
    }

    /// The keys under the message they act on, in words, while it waits: Esc unsends the newest
    /// waiting message, so only that one has them. Send now's key shows while a press would send,
    /// which takes an empty chat box ([`Self::send_waiting_on_key`]).
    pub(super) fn unsend_keys(&self, id: &str, p: &ChatAppearance) -> Option<AnyElement> {
        let newest = self.snapshot["unsending"].as_array()?.last()?;
        if newest["id"] != id || self.in_subagent {
            return None;
        }
        let s = p.scale;
        let key = |label: String, words: gpui::SharedString| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(5.0 * s))
                .whitespace_nowrap()
                .child(
                    div()
                        .when(!crate::hotkey_label::is_spaced_label(&label), |cap| {
                            cap.px(px(4.0 * s))
                                .rounded(px(4.0 * s))
                                .border_1()
                                .border_color(p.border)
                        })
                        .text_size(px(11.0 * s))
                        .line_height(px(15.0 * s))
                        .text_color(p.foreground)
                        .child(label),
                )
                .child(words)
        };
        let sends = newest["attaching"] != true
            && self.draft.is_empty()
            && !self.attachments_on_their_way();
        let send_now = sends
            .then(|| configured_label(SEND_NOW_HOTKEY))
            .flatten()
            .map(|label| key(label, ghostex_i18n::tr("send now").into()));
        let queue = self.tab_queues_waiting().then(|| {
            key(
                super::keyboard::chat_chord_label("tab"),
                ghostex_i18n::tr("queue").into(),
            )
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(12.0 * s))
                // 12px from the time on either side, with the row's own gap counted.
                .mx(px(if p.compact() { 4.0 } else { 8.0 } * s))
                .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME * s))
                .text_color(p.muted)
                .child(key(
                    super::keyboard::chat_chord_label("escape"),
                    ghostex_i18n::tr("unsend").into(),
                ))
                .children(queue)
                .children(send_now)
                .into_any_element(),
        )
    }

    /// Esc while a message waits: it comes back to the chat box and the agent keeps working, so
    /// this comes before Esc's interrupt. False when nothing waits.
    pub(super) fn unsend_on_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_unsending() {
            return false;
        }
        self.invoke(json!({"type":"unsend"}), cx);
        true
    }

    /// Esc for a waiting message while the keyboard is in the chat but not in its box: after a click
    /// on the messages, or in the moment before the box has drawn itself focused. What lies over the
    /// chat keeps its own Esc: the find bar and Catch up. The key that sends now stays the focused
    /// box's (packages/gx-chat-core/src/composer/unsend.rs has the user's words).
    pub(super) fn unsend_on_background_escape(
        &mut self,
        key: &gpui::Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        key.key == "escape"
            && !key.modifiers.shift
            && self.search_input.is_none()
            && !self.catch_up_keeps_keys(window, cx)
            && self.unsend_on_escape(cx)
    }

    /// The Unsend hotkey (Ctrl+Z, Cmd+Z on a Mac, unless changed in Settings > Hotkeys). It is the
    /// text field's undo key, so it only counts while the chat box is empty; with words in it the
    /// key undoes typing, as always.
    pub(super) fn unsend_on_key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.has_unsending()
            || !self.draft.is_empty()
            || self.attachments_on_their_way()
            || !is_hotkey(HOTKEY, key, cx)
        {
            return false;
        }
        self.unsend_on_escape(cx)
    }

    /// Whether Tab would queue what waits: a message that can be queued, and an empty chat box.
    fn tab_queues_waiting(&self) -> bool {
        super::keyboard::tab_queues()
            && self.draft.is_empty()
            && !self.attachments_on_their_way()
            && self.snapshot["unsending"]
                .as_array()
                .is_some_and(|waiting| waiting.iter().any(|waiting| waiting["canQueue"] == true))
    }

    /// Tab in an empty chat box queues every message that still waits and can be queued, as it
    /// queues the words while there are some. The repeats of a press still held do nothing
    /// ([`Self::send_waiting_on_key`]). True when the press is used up.
    pub(super) fn queue_waiting_on_key(
        &mut self,
        key: &gpui::Keystroke,
        held: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if key.key != "tab" || key.modifiers.modified() || !self.tab_queues_waiting() {
            return false;
        }
        if !held {
            self.invoke(json!({"type":"queueWaiting"}), cx);
        }
        true
    }

    /// The Send now hotkey (Cmd+Enter on a Mac, Ctrl+Enter elsewhere, unless changed in Settings >
    /// Hotkeys): everything that waits goes, in order. Only from an empty chat box, where the key
    /// sends nothing of its own. True when the press is used up.
    ///
    /// CDXC:SessionChat 2026-12-24 WHY: The key can be the one that just sent the message (Send
    /// with: Cmd+Enter, or Interrupt & Send), so the repeats of a press still held (`held`) are
    /// taken and do nothing; otherwise a slow finger would skip the wait. It comes before the
    /// approval and notice cards' own Cmd+Enter: a card that opens inside the wait must not have a
    /// press meant for the message allow a command.
    pub(super) fn send_waiting_on_key(
        &mut self,
        key: &gpui::Keystroke,
        held: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.has_unsending()
            || !self.draft.is_empty()
            || self.attachments_on_their_way()
            || !is_hotkey(SEND_NOW_HOTKEY, key, cx)
        {
            return false;
        }
        if !held {
            self.invoke(json!({"type":"sendWaitingNow"}), cx);
        }
        true
    }
}

/// Whether `key` presses the Unsend control, the new-chat Coordinator pill or the red i of a part
/// that didn't load (window/native_modal_kit/part_mark.rs), whichever the keyboard is on. Everywhere else in the chat Enter
/// and Space go to the chat box (`composer_background_key`), but an unsend has only seconds, and
/// the pill opens its explanation for the keyboard, so it answers it too. The red i is the only way to
/// try again.
pub(super) fn presses_control(key: &gpui::Keystroke, window: &Window) -> bool {
    matches!(key.key.as_str(), "enter" | "space")
        && !key.modifiers.modified()
        && (part_mark_has_keyboard(window)
            || window
                .context_stack()
                .iter()
                .any(|context| context.contains(KEY_CONTEXT)))
}

fn is_hotkey(id: &str, key: &gpui::Keystroke, cx: &App) -> bool {
    hotkey(id, cx).is_some_and(|own| own.key == key.key && own.modifiers == key.modifiers)
}

fn hotkey(id: &str, cx: &App) -> Option<gpui::Keystroke> {
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    let chord = crate::app::hotkeys::gpui_configured_hotkey_key_in(&snapshot, id)?;
    let platform = if super::keyboard::chat_mac_keys() {
        ghostex_settings_catalog::Platform::MacOs
    } else {
        ghostex_settings_catalog::Platform::current()
    };
    let key = ghostex_settings_catalog::hotkey_keystroke(&chord, platform)?;
    gpui::Keystroke::parse_with_os(&key, cx.platform_info().os).ok()
}

/// "Unsend (Ctrl+Z)": the other key, since Esc stands under the message; the word alone where the
/// user took the hotkey away.
fn unsend_tooltip() -> String {
    let name = ghostex_i18n::tr("Unsend");
    match configured_label(HOTKEY) {
        Some(key) => format!("{name} ({key})"),
        None => name.to_string(),
    }
}

/// A hotkey as the user has it now, in this keyboard's keycaps; `None` where they took it away.
fn configured_label(id: &str) -> Option<String> {
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    crate::app::hotkeys::gpui_configured_hotkey_key_in(&snapshot, id)
        .filter(|chord| !chord.is_empty())
        .map(|chord| super::keyboard::chat_chord_label(&chord))
}
