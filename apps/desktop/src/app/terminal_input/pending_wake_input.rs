//! Buffers keystrokes and pastes typed while a waking or mounting terminal does not yet have a
//! live `TerminalView` to receive them, then replays them in exact FIFO order once it attaches.
//!
//! CDXC:FocusRouting 2026-12-30 WHY:
//! Waking a sleeping terminal (or attaching a freshly opened terminal in Flow or Classic) runs an
//! asynchronous `/api/wakeSession` + attach-plan RPC before `TerminalModel::spawn` creates the
//! `TerminalView`. During that `ShellKeyboardOwner::TerminalMounting` window, GPUI focus is parked
//! on the root (or on the very first frame, still on the outgoing pane), so early keystrokes were
//! either dropped in `render/root.rs` or leaked into the previously focused pane, and Cmd/Ctrl+V
//! paste was rejected with "Terminal is still starting". Mirroring `pending_session_chat_typed_keys`
//! for chats, keep those early inputs per target terminal and replay them once the view is live,
//! discarding them cleanly if the terminal fails to open, closes, sleeps, or loses focus.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{KeyDownEvent, Window};

use crate::app::core::*;
use crate::app::helpers::project::terminal_state_types::GpuiEngineTerminalEventTarget;
use crate::app::model::app_modal_kind::GpuiAppModalKind;
use crate::app::model::runtime_state::PendingGpuiTerminalPasteConfirmation;
use crate::shared_settings;

/// Maximum time buffered early input stays valid while waiting for a terminal to wake and mount.
/// Local and remote wakes can take several seconds (especially on Windows/WSL or after a cold
/// start), while anything older than this is stale and discarded.
pub(crate) const PENDING_TERMINAL_INPUT_TTL: Duration = Duration::from_secs(30);
/// Hard cap on buffered events per mounting terminal so pathological key repeats cannot grow
/// unboundedly.
const PENDING_TERMINAL_INPUT_MAX_ITEMS: usize = 4096;
/// Hard cap on buffered paste bytes per mounting terminal.
const PENDING_TERMINAL_INPUT_MAX_PASTE_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingTerminalInput {
    KeyDown {
        event: KeyDownEvent,
        caps_lock: bool,
    },
    Paste(String),
}

struct PendingTerminalInputBuffer {
    started_at: Instant,
    items: Vec<PendingTerminalInput>,
    paste_bytes: usize,
}

#[derive(Default)]
pub(crate) struct PendingTerminalInputQueue {
    buffers: HashMap<GpuiEngineTerminalEventTarget, PendingTerminalInputBuffer>,
}

impl PendingTerminalInputQueue {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push_key_down(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        event: KeyDownEvent,
        caps_lock: bool,
    ) -> bool {
        self.push_at(
            target,
            PendingTerminalInput::KeyDown { event, caps_lock },
            Instant::now(),
        )
    }

    pub(crate) fn push_paste(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        text: String,
    ) -> bool {
        if text.is_empty() {
            return false;
        }
        self.push_at(target, PendingTerminalInput::Paste(text), Instant::now())
    }

    pub(crate) fn push_items(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        items: Vec<PendingTerminalInput>,
    ) {
        let now = Instant::now();
        for item in items {
            let _ = self.push_at(target, item, now);
        }
    }

    fn push_at(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        item: PendingTerminalInput,
        now: Instant,
    ) -> bool {
        let entry = self
            .buffers
            .entry(target)
            .or_insert_with(|| PendingTerminalInputBuffer {
                started_at: now,
                items: Vec::new(),
                paste_bytes: 0,
            });
        if now.duration_since(entry.started_at) > PENDING_TERMINAL_INPUT_TTL {
            entry.started_at = now;
            entry.items.clear();
            entry.paste_bytes = 0;
        }
        if entry.items.len() >= PENDING_TERMINAL_INPUT_MAX_ITEMS {
            return false;
        }
        if let PendingTerminalInput::Paste(text) = &item {
            let next_bytes = entry.paste_bytes.saturating_add(text.len());
            if next_bytes > PENDING_TERMINAL_INPUT_MAX_PASTE_BYTES {
                return false;
            }
            entry.paste_bytes = next_bytes;
        }
        entry.items.push(item);
        true
    }

    pub(crate) fn take(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
    ) -> Vec<PendingTerminalInput> {
        self.take_at(target, Instant::now())
    }

    fn take_at(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        now: Instant,
    ) -> Vec<PendingTerminalInput> {
        let Some(buffer) = self.buffers.remove(&target) else {
            return Vec::new();
        };
        if now.duration_since(buffer.started_at) > PENDING_TERMINAL_INPUT_TTL {
            return Vec::new();
        }
        buffer.items
    }

    pub(crate) fn discard(&mut self, target: GpuiEngineTerminalEventTarget) {
        self.buffers.remove(&target);
    }

    pub(crate) fn retain_only(&mut self, target: Option<GpuiEngineTerminalEventTarget>) {
        match target {
            Some(keep) => self.buffers.retain(|existing, _| *existing == keep),
            None => self.buffers.clear(),
        }
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.buffers.is_empty()
    }
}

/// Whether `event` is a real terminal keystroke that should be buffered while a terminal is waking
/// or mounting.
///
/// When `capture_pre_drain` is true, we are intercepting in `capture_key_down` during the single
/// frame before `drain_pending_keyboard_handoff` has moved focus off an outgoing pane. In that
/// phase, Ctrl-modified chords (except Windows AltGr) are left alone so app shortcuts on Windows
/// and Linux still dispatch normally. Once focus is parked on the root (`capture_pre_drain ==
/// false`), GPUI has already checked every app/strip hotkey, so remaining Ctrl/Alt terminal chords
/// (like Ctrl+C, Ctrl+L, Ctrl+R, Alt+B) can be buffered safely too.
pub(crate) fn should_buffer_terminal_key_down(
    event: &KeyDownEvent,
    capture_pre_drain: bool,
) -> bool {
    let keystroke = &event.keystroke;
    let modifiers = keystroke.modifiers;
    let key = keystroke.key.as_str();

    if matches!(
        key,
        "shift"
            | "control"
            | "alt"
            | "platform"
            | "function"
            | "capslock"
            | "dead"
            | "process"
            | "unidentified"
    ) {
        return false;
    }

    // Windows AltGr arrives as Ctrl+Alt with `prefer_character_input = true`.
    let windows_alt_gr = event.prefer_character_input
        && modifiers.control
        && modifiers.alt
        && !modifiers.platform
        && !modifiers.function
        && keystroke
            .key_char
            .as_deref()
            .is_some_and(|text| !text.is_empty() && !text.chars().any(char::is_control));

    if event.prefer_character_input && !windows_alt_gr {
        return false;
    }

    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn GhostexGpuiMacosImeInputSourceActive() -> bool;
        }
        if !modifiers.control
            && !modifiers.platform
            && unsafe { GhostexGpuiMacosImeInputSourceActive() }
        {
            return false;
        }
    }

    // Never hijack OS/Super/Cmd shortcuts.
    if modifiers.platform {
        return false;
    }

    // Windows closes the window with Alt+F4.
    if cfg!(target_os = "windows")
        && modifiers.alt
        && !modifiers.control
        && !modifiers.function
        && key == "f4"
    {
        return false;
    }

    if windows_alt_gr {
        return true;
    }

    if capture_pre_drain && modifiers.control {
        return false;
    }

    if modifiers.function {
        return false;
    }

    if keystroke
        .key_char
        .as_deref()
        .is_some_and(|text| !text.is_empty() && !text.chars().any(char::is_control))
    {
        return true;
    }

    if matches!(
        key,
        "enter"
            | "backspace"
            | "delete"
            | "tab"
            | "escape"
            | "space"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
    ) {
        return !capture_pre_drain || !modifiers.alt;
    }

    // Bubble phase only: Ctrl+<char> and Alt+<char> that were not claimed by any app hotkey.
    if !capture_pre_drain && (modifiers.control || modifiers.alt) && key.chars().count() == 1 {
        return true;
    }

    false
}

impl GhostexGpuiApp {
    pub(crate) fn buffer_pending_terminal_key_down(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        event: &KeyDownEvent,
        window: &Window,
        capture_pre_drain: bool,
    ) -> bool {
        if !should_buffer_terminal_key_down(event, capture_pre_drain) {
            return false;
        }
        self.pending_terminal_wake_input
            .push_key_down(target, event.clone(), window.capslock().on)
    }

    /// Replays any buffered early keystrokes and pastes for `target` in exact FIFO order once its
    /// `TerminalView` is live. Atomic removal ensures inputs are never doubled.
    pub(crate) fn flush_pending_terminal_wake_input(
        &mut self,
        target: GpuiEngineTerminalEventTarget,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(view) = self.gpui_engine_terminal_view_for_target(target) else {
            return false;
        };
        let items = self.pending_terminal_wake_input.take(target);
        if items.is_empty() {
            return false;
        }
        let paste_protection = shared_settings::shared_sidebar_settings_snapshot()
            .terminal_clipboard_paste_protection();
        for item in items {
            match item {
                PendingTerminalInput::KeyDown { event, caps_lock } => {
                    let _ = view.update(cx, |view, cx| {
                        view.replay_buffered_key_down(&event, caps_lock, cx)
                    });
                }
                PendingTerminalInput::Paste(text) => {
                    if paste_protection
                        && view.update(cx, |view, _cx| view.paste_requires_confirmation(&text))
                    {
                        let dialog_on_screen = self.terminal_paste_confirmation_dialog_open
                            && self.native_app_modal_kind()
                                == Some(GpuiAppModalKind::TerminalPasteConfirm);
                        if !dialog_on_screen {
                            self.pending_terminal_paste_confirmation =
                                Some(PendingGpuiTerminalPasteConfirmation { text, view });
                            self.open_terminal_paste_confirmation_modal(cx);
                            cx.notify();
                        }
                        // Stop replaying trailing keys (such as Enter) behind an unconfirmed paste.
                        break;
                    }
                    let _ = view.update(cx, |view, cx| view.paste_text(&text, cx));
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model::command_pane_ids::CommandSessionId;
    use crate::app::model::terminal_session_state::TerminalSessionId;
    use gpui::{Keystroke, Modifiers};

    fn key_event(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers,
                key: key.to_string(),
                key_char: key_char.map(str::to_string),
            },
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn buffers_and_flushes_keys_and_paste_in_fifo_order_without_doubling() {
        let mut queue = PendingTerminalInputQueue::new();
        let target = GpuiEngineTerminalEventTarget::Agents(TerminalSessionId(7));
        let now = Instant::now();

        let e_l = key_event("l", Some("l"), Modifiers::default());
        let e_s = key_event("s", Some("s"), Modifiers::default());
        let e_enter = key_event("enter", None, Modifiers::default());

        assert!(queue.push_at(
            target,
            PendingTerminalInput::KeyDown {
                event: e_l.clone(),
                caps_lock: false,
            },
            now,
        ));
        assert!(queue.push_at(
            target,
            PendingTerminalInput::KeyDown {
                event: e_s.clone(),
                caps_lock: false,
            },
            now,
        ));
        assert!(queue.push_at(
            target,
            PendingTerminalInput::Paste(" /tmp".to_string()),
            now
        ));
        assert!(queue.push_at(
            target,
            PendingTerminalInput::KeyDown {
                event: e_enter.clone(),
                caps_lock: false,
            },
            now,
        ));

        let flushed = queue.take_at(target, now + Duration::from_secs(1));
        assert_eq!(
            flushed,
            vec![
                PendingTerminalInput::KeyDown {
                    event: e_l,
                    caps_lock: false,
                },
                PendingTerminalInput::KeyDown {
                    event: e_s,
                    caps_lock: false,
                },
                PendingTerminalInput::Paste(" /tmp".to_string()),
                PendingTerminalInput::KeyDown {
                    event: e_enter,
                    caps_lock: false,
                },
            ]
        );
        // Second take is empty (no doubling).
        assert!(
            queue
                .take_at(target, now + Duration::from_secs(1))
                .is_empty()
        );
        assert!(queue.is_empty());
    }

    #[test]
    fn discards_on_focus_change_close_failure_and_ttl_expiry() {
        let mut queue = PendingTerminalInputQueue::new();
        let a = GpuiEngineTerminalEventTarget::Agents(TerminalSessionId(1));
        let b = GpuiEngineTerminalEventTarget::Command(CommandSessionId(2));
        let now = Instant::now();

        let e = key_event("a", Some("a"), Modifiers::default());
        assert!(queue.push_at(
            a,
            PendingTerminalInput::KeyDown {
                event: e.clone(),
                caps_lock: false,
            },
            now,
        ));
        assert!(queue.push_at(
            b,
            PendingTerminalInput::KeyDown {
                event: e.clone(),
                caps_lock: false,
            },
            now,
        ));

        // Retaining only `a` drops `b`.
        queue.retain_only(Some(a));
        assert!(queue.take_at(b, now).is_empty());

        // Discarding `a` (close / failed open) drops its buffered input.
        queue.discard(a);
        assert!(queue.take_at(a, now).is_empty());

        // Expired entries are discarded on take.
        assert!(queue.push_at(
            a,
            PendingTerminalInput::KeyDown {
                event: e.clone(),
                caps_lock: false,
            },
            now,
        ));
        assert!(
            queue
                .take_at(a, now + PENDING_TERMINAL_INPUT_TTL + Duration::from_secs(1))
                .is_empty()
        );

        // Fresh input after an expired batch resets the batch instead of keeping stale items.
        assert!(queue.push_at(a, PendingTerminalInput::Paste("old".to_string()), now,));
        let later = now + PENDING_TERMINAL_INPUT_TTL + Duration::from_secs(2);
        assert!(queue.push_at(a, PendingTerminalInput::Paste("new".to_string()), later,));
        assert_eq!(
            queue.take_at(a, later),
            vec![PendingTerminalInput::Paste("new".to_string())]
        );
    }

    #[test]
    fn key_filter_accepts_typing_and_terminal_keys_and_rejects_shortcuts_and_dead_keys() {
        let plain = Modifiers::default();
        assert!(should_buffer_terminal_key_down(
            &key_event("a", Some("a"), plain),
            true
        ));
        assert!(should_buffer_terminal_key_down(
            &key_event("enter", None, plain),
            true
        ));
        assert!(should_buffer_terminal_key_down(
            &key_event("backspace", None, plain),
            true
        ));
        assert!(should_buffer_terminal_key_down(
            &key_event("tab", None, plain),
            true
        ));
        assert!(should_buffer_terminal_key_down(
            &key_event("up", None, plain),
            true
        ));

        // Modifier-only and dead keys are rejected.
        assert!(!should_buffer_terminal_key_down(
            &key_event(
                "shift",
                None,
                Modifiers {
                    shift: true,
                    ..plain
                }
            ),
            false
        ));
        assert!(!should_buffer_terminal_key_down(
            &key_event("dead", None, plain),
            false
        ));

        // Platform/Cmd chords are never buffered.
        assert!(!should_buffer_terminal_key_down(
            &key_event(
                "w",
                Some("w"),
                Modifiers {
                    platform: true,
                    ..plain
                }
            ),
            false
        ));

        // Ctrl+C is skipped in pre-drain capture (so Windows/Linux app hotkeys work),
        // but accepted in bubble phase once focus is on root and hotkeys had first dibs.
        let ctrl_c = key_event(
            "c",
            None,
            Modifiers {
                control: true,
                ..plain
            },
        );
        assert!(!should_buffer_terminal_key_down(&ctrl_c, true));
        assert!(should_buffer_terminal_key_down(&ctrl_c, false));

        // Windows AltGr (Ctrl+Alt + prefer_character_input + printable key_char) is accepted
        // in both phases.
        let mut alt_gr_at = key_event(
            "q",
            Some("@"),
            Modifiers {
                control: true,
                alt: true,
                ..plain
            },
        );
        alt_gr_at.prefer_character_input = true;
        assert!(should_buffer_terminal_key_down(&alt_gr_at, true));
        assert!(should_buffer_terminal_key_down(&alt_gr_at, false));

        // Dead-key prefer_character_input (without AltGr) is rejected.
        let mut dead_prefer = key_event("e", Some("´"), plain);
        dead_prefer.prefer_character_input = true;
        assert!(!should_buffer_terminal_key_down(&dead_prefer, false));
    }
}
