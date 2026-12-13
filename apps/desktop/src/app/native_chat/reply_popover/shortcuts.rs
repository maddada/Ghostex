//! Keyboard input for the Reply textarea. Button clicks and shortcuts share the popover's
//! single close path, including the chat core's quote, draft and send handling.
use super::super::keyboard::{chat_chord_label, chat_mac_keys};
use super::{ReplyAction, ReplyPopover};
use ghostex_settings_catalog::{Platform, hotkey_definition, hotkeys::reply_keystroke};
use gpui::{
    App, Context, EntityInputHandler as _, Focusable as _, Keystroke, Subscription, Window,
};

pub(super) struct PendingEnter {
    action: ReplyAction,
    command: bool,
}

struct Binding {
    chord: String,
    key: Keystroke,
}

impl Binding {
    fn new(chord: &str, cx: &App) -> Option<Self> {
        let platform = if chat_mac_keys() {
            Platform::MacOs
        } else {
            Platform::current()
        };
        let key = reply_keystroke(chord, platform)?;
        let key = Keystroke::parse_with_os(&key, cx.platform_info().os).ok()?;
        Some(Self {
            chord: chord.into(),
            key,
        })
    }

    fn matches(&self, key: &Keystroke) -> bool {
        self.key.key == key.key && self.key.modifiers == key.modifiers
    }
}

pub(super) struct Shortcuts {
    add: Option<Binding>,
    send: Option<Binding>,
    alternate: Option<Binding>,
}

impl Shortcuts {
    pub(super) fn hint(&self, action: ReplyAction) -> String {
        match action {
            ReplyAction::AddToPrompt => &self.add,
            ReplyAction::Send => &self.send,
        }
        .as_ref()
        .map(|binding| chat_chord_label(&binding.chord))
        .unwrap_or_default()
    }

    fn action(&self, key: &Keystroke) -> Option<ReplyAction> {
        if self
            .add
            .as_ref()
            .is_some_and(|binding| binding.matches(key))
        {
            Some(ReplyAction::AddToPrompt)
        } else if self
            .send
            .iter()
            .chain(&self.alternate)
            .any(|binding| binding.matches(key))
        {
            Some(ReplyAction::Send)
        } else {
            None
        }
    }
}

impl ReplyPopover {
    pub(super) fn shortcuts(&self, cx: &App) -> Shortcuts {
        let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
        // The same card hosts question answers. Their buttons keep their own original keys.
        let configured = |id: &str| {
            if self.question.is_some() {
                return Binding::new(hotkey_definition(id)?.default_key, cx);
            }
            let chord = crate::app::hotkeys::gpui_configured_hotkey_key_in(&snapshot, id)?;
            Binding::new(&chord, cx)
        };
        let add = configured("replyAddToPrompt");
        // While the two rows conflict (including halfway through a swap), never send.
        let available = |key: &Binding| !add.as_ref().is_some_and(|a| a.matches(&key.key));
        let send = configured("replySend").filter(available);
        // Enter also accepted Cmd/Ctrl+Enter before these keys were configurable. Retire
        // that alias on rebind or clear, and always yield to an explicit Add binding.
        let alternate = hotkey_definition("replySend").and_then(|definition| {
            let primary = send.as_ref()?;
            if primary.chord != definition.default_key {
                return None;
            }
            Binding::new(definition.alternate_default_keys.first()?, cx).filter(available)
        });
        Shortcuts {
            add,
            send,
            alternate,
        }
    }

    // GPUI dispatches bindings before key-down listeners. Intercept in this window only,
    // before the textarea handles Enter. Unassigned Enter and Shift+Enter stay newlines.
    pub(super) fn intercept_shortcuts(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let owner = window.window_handle();
        let view = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != owner
                || event.input_preference == gpui::InputPreference::CharacterInput
            {
                return;
            }
            let _ = view.update(cx, |popover, cx| {
                if popover.closed || !popover.input.read(cx).focus_handle(cx).is_focused(window) {
                    return;
                }
                let key = &event.keystroke;
                let enter = key.key == "enter";
                if enter && popover.pending_enter.is_some() {
                    // Repeats can arrive with a modifier already released.
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if !enter
                    && key.modifiers == gpui::Modifiers::default()
                    && key.key.chars().count() == 1
                {
                    return;
                }
                let action = popover.shortcuts(cx).action(key);
                if !enter && action.is_none() {
                    return;
                }
                if popover.input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }) {
                    // An IME owns Enter until it commits. Don't let the textarea replace
                    // the marked range with a newline or a mention.
                    if enter {
                        cx.stop_propagation();
                    }
                    return;
                }
                if enter
                    && key.modifiers == gpui::Modifiers::default()
                    && popover.mention_menu.is_some()
                {
                    return;
                }
                let Some(action) = action else { return };
                window.prevent_default();
                cx.stop_propagation();
                if enter {
                    popover.pending_enter = Some(PendingEnter {
                        action,
                        command: key.modifiers.platform && chat_mac_keys(),
                    });
                } else {
                    popover.close(Some(action), true, cx);
                }
            });
        })
    }

    // CDXC:SessionChat 2026-12-13 WHY: Closing on Enter down transfers a held key's repeats to the main composer, where the first repeat can immediately send the quote the user just added. Keep focus here until release, with the action chosen on key down.
    pub(super) fn release_enter(
        &mut self,
        event: &gpui::KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "enter" && self.pending_enter.is_some() {
            cx.stop_propagation();
            self.finish_enter(window, cx);
        }
    }

    // macOS may omit the Enter key-up while Command is held. Releasing Command
    // completes that chord too, without dispatching twice if both events arrive.
    pub(super) fn release_command(
        &mut self,
        event: &gpui::ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.modifiers.platform && self.pending_enter.as_ref().is_some_and(|key| key.command) {
            self.finish_enter(window, cx);
        }
    }

    fn finish_enter(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(key) = self.pending_enter.take()
            && !self.closed
            && self.input.read(cx).focus_handle(cx).is_focused(window)
        {
            self.close(Some(key.action), true, cx);
        }
    }
}
