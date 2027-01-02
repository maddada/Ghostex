use super::state::NativeChatView;
use gpui::{Context, EntityInputHandler as _, Focusable as _, Window};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
struct ComposerKey {
    key: String,
}

/// Keys intercepted by the Reply popover's compact mention menu (`reply_popover.rs`) only while
/// the menu is open (the `"ReplyPopoverMenu"` key context is attached only then, so the textarea's
/// own bindings stay untouched whenever the menu is closed).
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(super) struct ReplyPopoverMenuKey {
    pub(super) key: String,
}
struct ComposerKeysRegistered;
impl gpui::Global for ComposerKeysRegistered {}

/// Whether the chat's own chords and their labels use the Mac keys (Cmd for the primary
/// modifier, ⌘⌥⌃⇧ glyphs). The desktop decides when it is compiled; the browser build asks the
/// browser, so a Mac browser gets Cmd like the desktop.
///
/// CDXC:WebGpui 2026-10-16 DECISION:
/// User: "Fix them", for the chat's chords that a Mac browser got as Ctrl: Cmd+Enter (send), Cmd+Home/End, the notice's Cmd+Enter and the ⌘ shortcut labels use Cmd like the desktop. gpui's `secondary-` and `cfg!(target_os = "macos")` are fixed at compile time (Ctrl and the Windows labels in wasm), so chat-owned chords and labels go through this instead. App hotkeys keep their own bindings and labels (`app/hotkeys.rs`).
pub(super) fn chat_mac_keys() -> bool {
    crate::terminal_element::uses_macos_text_editing()
}

/// A chat chord with the primary modifier (`cmd-` on a Mac keyboard, `ctrl-` elsewhere): what
/// gpui's `secondary-` means, decided by [`chat_mac_keys`].
pub(super) fn primary_chord(rest: &str) -> String {
    format!("{}-{rest}", if chat_mac_keys() { "cmd" } else { "ctrl" })
}

/// Whether `modifiers` hold exactly the primary modifier's key out of Cmd and Ctrl
/// (`Modifiers::secondary`, decided by [`chat_mac_keys`]).
pub(super) fn primary_held(modifiers: &gpui::Modifiers) -> bool {
    if chat_mac_keys() {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// A shortcut label for a chat-owned chord, in the Mac or the Windows/Linux spelling by
/// [`chat_mac_keys`].
pub(super) fn chat_chord_label(chord: &str) -> String {
    crate::hotkey_label::hotkey_chord_label(chord, chat_mac_keys())
}

pub(super) fn register(cx: &mut gpui::App) {
    if cx.has_global::<ComposerKeysRegistered>() {
        return;
    }
    cx.set_global(ComposerKeysRegistered);
    // CDXC:SessionChat 2026-09-23 SEE-ALSO:
    // React's session-chat-lexical-input.tsx uses the primary modifier with Home/End for document movement and Shift selection. The native input only supplies macOS document-arrow defaults.
    let document_moves = [
        crate::app::hotkeys::gpui_runtime_key_binding(
            &primary_chord("home"),
            gpui_component::input::MoveToStart,
            Some("NativeChat > Input"),
            cx,
        ),
        crate::app::hotkeys::gpui_runtime_key_binding(
            &primary_chord("end"),
            gpui_component::input::MoveToEnd,
            Some("NativeChat > Input"),
            cx,
        ),
    ];
    let document_selections = [
        crate::app::hotkeys::gpui_runtime_key_binding(
            &primary_chord("shift-home"),
            gpui_component::input::SelectToStart,
            Some("NativeChat > Input"),
            cx,
        ),
        crate::app::hotkeys::gpui_runtime_key_binding(
            &primary_chord("shift-end"),
            gpui_component::input::SelectToEnd,
            Some("NativeChat > Input"),
            cx,
        ),
    ];
    cx.bind_keys(document_moves);
    cx.bind_keys(document_selections);
    let send = primary_chord("enter");
    let select_line = primary_chord("l");
    // Delete Line on a Mac, delete to the end of the line on Windows and Linux.
    let shift_k = primary_chord("shift-k");
    let composer_keys: Vec<_> = [
        ("enter", "enter"),
        ("shift-enter", "enter"),
        (send.as_str(), "enter"),
        // Interrupt and send; on Windows and Linux this is the send chord when Enter adds a line,
        // and Ctrl+Shift+Enter keeps Interrupt and send available.
        ("ctrl-enter", "enter"),
        ("ctrl-shift-enter", "enter"),
        ("alt-enter", "enter"),
        ("up", "up"),
        ("shift-up", "up"),
        ("alt-up", "up"),
        ("down", "down"),
        ("shift-down", "down"),
        // Line commands (`composer_line_command` in `edit_shortcuts.rs`); Ctrl+Shift+K is a
        // `composer_terminal_chord` there.
        ("alt-down", "down"),
        ("alt-shift-up", "up"),
        ("alt-shift-down", "down"),
        (select_line.as_str(), "l"),
        (shift_k.as_str(), "k"),
        ("tab", "tab"),
        ("shift-tab", "tab"),
        ("escape", "escape"),
        // CDXC:SessionChat 2026-09-18 SEE-ALSO: The terminal chords the composer answers itself (`composer_terminal_chord`), matching `sessionChatTerminalShortcut`; `edit_shortcuts.rs` keeps the kill buffer.
        ("ctrl-u", "u"),
        ("ctrl-y", "y"),
    ]
    .into_iter()
    // Elsewhere Ctrl+K must stay unbound here: this context would win over the app-wide Search key.
    .chain(chat_mac_keys().then_some(("ctrl-k", "k")))
    .map(|(binding, key)| {
        crate::app::hotkeys::gpui_runtime_key_binding(
            binding,
            ComposerKey { key: key.into() },
            Some("NativeChat > Input"),
            cx,
        )
    })
    .collect();
    cx.bind_keys(composer_keys);
    let reply_menu_keys: Vec<_> = [
        ("up", "up"),
        ("down", "down"),
        ("enter", "enter"),
        ("tab", "tab"),
        ("escape", "escape"),
    ]
    .into_iter()
    .map(|(binding, key)| {
        crate::app::hotkeys::gpui_runtime_key_binding(
            binding,
            ReplyPopoverMenuKey { key: key.into() },
            Some("ReplyPopoverMenu > Input"),
            cx,
        )
    })
    .collect();
    cx.bind_keys(reply_menu_keys);
}

/// CDXC:SessionChat 2026-09-17 WHY:
/// GPUI resolves input key bindings before key listeners. Chat-scoped actions let suggestions, history and queueing precede the editor's Enter, arrows and indentation; unhandled bindings continue to the input.
pub(super) trait ComposerInputActions: gpui::InteractiveElement + Sized {
    fn composer_input_actions(self, cx: &Context<NativeChatView>) -> Self {
        self.key_context("NativeChat").capture_action(cx.listener(
            |chat, action: &ComposerKey, window, cx| {
                chat.composer_bound_key(&action.key, window, cx);
            },
        ))
    }
}
impl<T: gpui::InteractiveElement> ComposerInputActions for T {}

impl NativeChatView {
    /// Whether 1 to 9 answer the question on screen now, so whether its rows show their numbers. Any
    /// field of the chat keeps them: a digit typed in the find bar is part of the search.
    ///
    /// CDXC:SessionChat 2026-12-25 DECISION:
    /// User: "Show the numbers only when they work. No number stands there while the box has the keyboard. Nothing can be answered by accident." The question card and a terminal question's numbered rows share it; the place of the number stays free, so no row moves when it comes back.
    pub(super) fn number_keys_answer(&self, window: &Window, cx: &gpui::App) -> bool {
        // While a secret request waits, a digit goes to its private field (`secret_card_key`).
        !self.secret_request_open()
            && !self.secret_floats_over_box()
            && !self.chat_text_field_focused(window, cx)
    }

    /// The empty box shows a suggested next message, which Tab puts in it.
    fn next_message_shown(&self) -> bool {
        self.snapshot["composerNextMessage"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
            && prompt_suggestions_on()
    }

    /// Tab or Shift+Tab while Tab indents: whether the key was the text's, not the focus's.
    fn indent_with_tab(
        &mut self,
        outdent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use super::edit_shortcuts::ComposerLineCommand;
        let writing = self.input.as_ref().is_some_and(|input| {
            let input = input.read(cx);
            let empty = input.value().is_empty();
            // An empty box has no indent to take away, and its suggested message is Tab's first.
            input.focus_handle(cx).is_focused(window)
                && (!empty || !outdent && !self.next_message_shown())
        });
        if !writing {
            return false;
        }
        if outdent {
            return self.composer_line_edit(ComposerLineCommand::Outdent, window, cx);
        }
        self.composer_line_edit(ComposerLineCommand::Indent, window, cx);
        true
    }

    pub(super) fn composer_bound_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_held = self.composer_held_key.as_deref() == Some(key);
        self.composer_held_key = Some(key.to_owned());
        let let_go = std::mem::take(&mut self.composer_chord_let_go);
        self.composer_key_down_as(
            &gpui::KeyDownEvent {
                keystroke: gpui::Keystroke {
                    key: key.to_owned(),
                    modifiers: window.modifiers(),
                    key_char: None,
                },
                is_held,
                prefer_character_input: false,
            },
            is_held && !let_go,
            window,
            cx,
        );
    }
    pub(crate) fn composer_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.glide.stop();
        self.composer_key_down_as(event, event.is_held, window, cx);
    }

    /// `chord_held` is `is_held` that also ends when a modifier is let go (`composer_chord_let_go`).
    fn composer_key_down_as(
        &mut self,
        event: &gpui::KeyDownEvent,
        chord_held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // React dropped a pending pill open on any key press (`onKeyDownCapture` on its composer).
        self.cancel_composer_reference_open();
        if event.keystroke.key == "escape" && self.board.notice.escape_repeats() {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.work_card_key_down(event, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // A Live page's "Ask for changes" box answers its own keys, and none of the chat's.
        if self.is_page_box() {
            self.page_box_key_down(event, window, cx);
            return;
        }
        // The card over the box of a chat that did not start answers its own keys, and Tab goes to it.
        if let Some(card) = &self.start_failure {
            let card = card.read(cx).focus_handle();
            if card.contains_focused(window, cx) {
                return;
            }
            let keys = &event.keystroke;
            let others = keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform;
            if keys.key == "tab" && !others {
                card.focus(window, cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        // That box under Catch up's Live page is a view of its own inside this one, and its keys
        // pass here first.
        if self.board.catch_up_page.change_box.has_keyboard(window, cx) {
            return;
        }
        // The question keys (Control+Option+Enter, the arrows) reach their app hotkeys, never the
        // chat box's own Enter and arrow handling (question_steps.rs).
        if is_question_step_keystroke(&event.keystroke) {
            return;
        }
        // A chat extension's action key (`mod+e`), and Escape on the Extensions menu
        // (chat_extensions.rs).
        if self.chat_extension_key(event, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // Send's popup takes the arrows, Enter and Escape while it is open (send_popup.rs).
        if self.send_popup_key_down(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // The Work panel's Topic field owns Escape while it has focus: it cancels the rewrite.
        if self.work_topic_key_down(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // The Inbox's search takes the arrows, Enter and Escape while its field has the keyboard.
        if self.inbox_search_key_down(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // The find bar over Catch up's Live page owns every key while its field has the keyboard
        // (catch_up_page.rs): Catch up's own keys below are never taken from it.
        if let Some(taken) = self.catch_up_find_key_down(event, window, cx) {
            if taken {
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        // Catch up's card takes its keys (Settings > Hotkeys' Catch up rows), Enter and Escape while it has the keyboard, or shows and the chat box is empty
        // (inbox_catch_up.rs), so typing is never taken.
        let catch_up_has_keys = self.catch_up_has_keys(window, cx);
        let draft_typed = !catch_up_has_keys
            && self
                .input
                .as_ref()
                .is_some_and(|input| !input.read(cx).value().is_empty());
        // The transcript's find field and the chat's other fields keep their own typing.
        let other_field_focused = self
            .search_input
            .iter()
            .chain(self.inbox_search_input())
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
            || self
                .answer_input
                .iter()
                .map(|(_, input)| input)
                .chain(self.async_answer_input.iter().map(|(_, input)| input))
                .chain(self.note_input.iter())
                .chain(self.form_inputs.values().map(|entry| &entry.input))
                .chain(self.board.topic_edit.iter().map(|(input, _)| input))
                .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
            // Everything but Escape typed in a private field is the secret's.
            || event.keystroke.key != "escape"
                && self
                    .secret_fields()
                    .any(|input| input.focus_handle(cx).is_focused(window));
        if !draft_typed && !other_field_focused && self.inbox_catch_up_key_down(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // A letter or an arrow that is none of its keys stays out of the chat, which it covers.
        // Chords go on (Copy of the card's text), but not into the chat box
        // (`composer_background_key`).
        let keys = &event.keystroke;
        let modifiers = keys.modifiers;
        let plain = !modifiers.platform && !modifiers.control && !modifiers.alt;
        if self.catch_up_keeps_keys(window, cx)
            && (super::edit_shortcuts::typed_text(keys).is_some()
                || plain && !matches!(keys.key.as_str(), "enter" | "escape" | "tab"))
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // Session Inbox keyboard triage (Cmd+Shift+I / Up / Down / Enter / E / S / Escape; all
        // rebindable in Settings > Hotkeys).
        if self.inbox_key_down(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // The search field owns Enter, the arrows and Escape while it has focus.
        if self.search_key_down(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // An open `/resume` picker or pass-through screen takes the arrows, Enter and Escape, but
        // never from another of the chat's text fields (the Topic, the find bar, a note): what is
        // typed there stays there.
        if !self.other_chat_text_field_focused(window, cx)
            && self.terminal_picker_key_down(event, window, cx)
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        /*
        CDXC:SessionChat 2026-09-18 WHY:
        React's image viewer closed on Escape from a capture listener on the whole chat surface
        (session-chat-image-viewer.tsx (deleted 2026-10-01)), ahead of the composer's interrupt. The native viewer is a
        child window over the same pane, so the pane answers Escape for it too and the picture
        closes whichever of the two windows the keystroke reached.
        */
        if self.image_viewer.request.is_some()
            && event.keystroke.key == "escape"
            && !event.keystroke.modifiers.platform
        {
            self.close_image_viewer(cx);
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if event.keystroke.key == "escape"
            && !event.keystroke.modifiers.modified()
            && self.close_staying_list(cx)
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // The subagent transcript is modal: Escape closes it and nothing behind it takes a
        // keystroke, the focus trap React's dialog applied. Application chords still pass.
        if self.snapshot["subagent"].is_object() && !event.keystroke.modifiers.platform {
            if event.keystroke.key == "escape" && !event.is_held {
                self.invoke(json!({"type":"subagentClose"}), cx);
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // A held Enter's repeats never send text the key warning is holding (secret_send_warning.rs).
        // A held Tab's repeats never queue either: Tab is Queue's key, and its repeats came faster
        // than the second press the warning waits for.
        let composer_focused = self
            .input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if event.is_held
            && ((event.keystroke.key == "enter"
                && (self.secret_send_warned() || self.compact_prompt_open()))
                || (event.keystroke.key == "tab" && composer_focused))
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // An open secret request card owns every keystroke bound for the chat box (#648).
        if self.secret_card_key(&event.keystroke, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let this = self;

        let key = &event.keystroke;
        for input in this
            .input
            .iter()
            .chain(this.answer_input.iter().map(|(_, input)| input))
            .chain(this.async_answer_input.iter().map(|(_, input)| input))
        {
            if input.read(cx).focus_handle(cx).is_focused(window)
                && input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                })
            {
                return;
            }
        }
        // A character typed with transcript text selected opens its Reply card (selection_bar.rs).
        if this.type_to_reply(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if key.key == "enter" && !key.modifiers.shift {
            let focused = |input: &gpui::Entity<gpui_component::input::TextareaState>| {
                input.read(cx).focus_handle(cx).is_focused(window)
            };
            let command = if this
                .async_answer_input
                .as_ref()
                .is_some_and(|(_, input)| focused(input))
            {
                Some("asyncQuestionSend")
            } else if this
                .answer_input
                .as_ref()
                .is_some_and(|(_, input)| focused(input))
            {
                Some("questionNext")
            } else {
                None
            };
            if let Some(command) = command {
                if !event.is_held {
                    this.invoke(json!({"type":command}), cx);
                }
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
        }
        // Answer editors own typing, selection and newline keys after their explicit submit shortcut above.
        // Match React's editable-target guard before considering background typing into the composer.
        if this
            .answer_input
            .iter()
            .chain(this.async_answer_input.iter())
            .map(|(_, input)| input)
            .chain(this.note_input.iter())
            .chain(this.form_inputs.values().map(|entry| &entry.input))
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
            // The Work panel's Topic field (work_topic.rs): its digits never answer a card.
            || this
                .board
                .topic_edit
                .iter()
                .any(|(input, _)| input.read(cx).focus_handle(cx).is_focused(window))
        {
            cx.propagate();
            return;
        }
        if this.snapshot["questionCard"]["visible"] == true
            && this.snapshot["prompt"]["kind"] == "question"
        {
            let editing = !this.number_keys_answer(window, cx);
            let collapsed = this
                .collapsed
                .contains(&format!("question:{}", this.snapshot["prompt"]));
            if !editing
                && !collapsed
                && !event.is_held
                && !key.modifiers.platform
                && !key.modifiers.control
                && !key.modifiers.alt
                && let Ok(digit @ 1..=9) = key.key.parse::<usize>()
            {
                this.invoke(
                    json!({"type":"questionOption","index":digit - 1,"keyed":true}),
                    cx,
                );
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        // A live terminal dialog's numbered rows answer their number keys like a question card's
        // options (dialog_rows.rs in the chat core). Not while the dialog is an approval drawn as a
        // dock row, which shows no numbers (gx-chat-core extras/dock_approvals.rs).
        if this.snapshot["noticeVisible"] == true
            && this.snapshot["terminalNotice"]["numbered"] == true
            && this.approval_in_dock() != "notice"
            && this.snapshot["questionCard"]["busy"] != true
            && !key.modifiers.platform
            && !key.modifiers.control
            && !key.modifiers.alt
            && let Ok(digit @ 1..=9) = key.key.parse::<u64>()
        {
            let editing = !this.number_keys_answer(window, cx);
            let answer = this.snapshot["terminalNotice"]["choices"]
                .as_array()
                .and_then(|choices| choices.iter().find(|choice| choice["number"] == digit))
                .map(|choice| choice["answer"].clone());
            if !editing && let Some(answer) = answer {
                if !event.is_held {
                    this.invoke(json!({"type":"answer","answer":answer}), cx);
                }
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
        }
        // A thread's approval on screen here answers to its rows' numbers (relayed_answers.rs).
        if !key.modifiers.platform
            && !key.modifiers.control
            && !key.modifiers.alt
            && let Ok(digit @ 1..=9) = key.key.parse::<usize>()
            && this.number_keys_answer(window, cx)
            && let Some(answer) = this.relayed_key_answer(digit)
        {
            if !event.is_held {
                this.invoke(answer, cx);
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if (this.input.is_none() || this.input_needs_sync) && this.maximized_window.is_none() {
            this.ensure_input(window, cx);
        }
        let Some(input) = this.input.clone() else {
            return;
        };
        let input_focused = input.read(cx).focus_handle(cx).is_focused(window);
        // A background Enter that `composer_background_key` forwards here after focusing the
        // composer is the composer's own Enter: routing it back there would recurse (#1065).
        if !super::edit_shortcuts::forwarding_background_enter()
            && (!input_focused || !this.composer_painted_focused())
        {
            // Another chat field (find bar, note, answer, secret card) owns its own typing.
            // Until `Textarea::paint` has actually painted `input` focused, its
            // PlatformInputHandler is not installed on the window yet, so every key arriving
            // before that paint routes through `composer_background_key` instead of being dropped.
            if (!input_focused && this.chat_text_field_focused(window, cx))
                || (input_focused && this.other_chat_text_field_focused(window, cx))
            {
                return;
            }
            if key.key == "escape" && !key.modifiers.shift && this.dismiss_compact_prompt(cx) {
                // Escape closes an open compact-before-sending prompt even when triggered by
                // clicking Send or after focus moved to the card or chat background.
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
            /*
            CDXC:SessionChat 2026-09-18 DECISION:
            User (2026-09-06 and 2026-09-07, React composer): arrows and text-editing chords act on
            the composer even when only the chat background is focused. The shared rules decide what
            counts as typing intent; everything else keeps its own keyboard ownership here.
            */
            // Enter and Space press a focused Unsend control instead of going to the composer.
            if super::unsend::presses_control(key, window) {
                return;
            }
            // Esc is named under a waiting message, so it works after a click in the chat too.
            if this.unsend_on_background_escape(key, window, cx) {
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
            if this.side_question_key(key, cx) || this.composer_background_key(key, window, cx) {
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        // A message still waits and the box is empty: the key sends it now (unsend.rs).
        if this.send_waiting_on_key(key, chord_held, cx)
            || this.queue_waiting_on_key(key, chord_held, cx)
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if let Some(command) = super::edit_shortcuts::composer_terminal_chord(key) {
            this.composer_terminal_edit(command, cx);
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if key.key == "enter"
            && key.modifiers.alt
            && !key.modifiers.shift
            && !key.modifiers.control
            && !key.modifiers.platform
        {
            if this.pending_suggestion_pick {
                if !event.is_held {
                    this.send_after_suggestion_pick = Some("compact");
                }
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
            this.submit("compact", window, cx);
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if this.pending_suggestion_pick {
            if key.key == "enter" {
                if event.is_held {
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
                if let Some(mode) = send_mode_for_enter(key) {
                    this.send_after_suggestion_pick = Some(mode);
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
            }
            this.pending_suggestion_pick = false;
            this.send_after_suggestion_pick = None;
        }
        this.update_suggestion_selection(cx);
        let suggestions = &this.snapshot["suggestions"];
        if suggestions.is_object()
            && (key.key == "escape"
                || suggestions["rows"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
                    && (matches!(key.key.as_str(), "up" | "down" | "tab")
                        || key.key == "enter" && (!key.modifiers.shift || skips_unsend(key))))
        {
            this.suggestions.clear_hover();
            if key.key == "enter" && suggestions["sendOnEnter"] == true {
                let mode = if skips_unsend(key) {
                    "skipUnsend"
                } else {
                    "send"
                };
                this.submit(mode, window, cx);
            } else {
                if matches!(key.key.as_str(), "enter" | "tab") {
                    this.pending_suggestion_pick = true;
                    this.send_after_suggestion_pick = None;
                }
                this.invoke(json!({"type":"suggestionKey","key":key.key}), cx);
            }
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        let primary = key.key == "enter"
            && !key.modifiers.shift
            && !key.modifiers.alt
            && primary_held(&key.modifiers)
            && !(key.modifiers.platform && key.modifiers.control);
        let secondary = key.key == "escape"
            && !key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.platform
            && !key.modifiers.control;
        if (primary || secondary) && this.shows_last_picture() {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // CDXC:SessionChat 2026-12-24 DECISION:
        // User (Q2568), on Esc with an approval card up while a sent message still waits: "Take the message back first". The next press answers the card. The repeats of a held Esc do nothing while a card is up: they would go on to the interrupt below, whose Escape in the agent's terminal denies the approval too.
        let card_up = this.snapshot["noticeVisible"] == true
            || (this.snapshot["questionCard"]["visible"] == true
                && this.snapshot["prompt"]["kind"] == "approval");
        // What is open over the chat box, and a recording, close first too, as they do with no card up: Escape meant for them denied the approval.
        if secondary
            && card_up
            && (event.is_held
                || this.dismiss_compact_prompt(cx)
                || this.cancel_dictation(cx)
                || this.unsend_on_escape(cx))
        {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if secondary && card_up && this.maximized_window.is_some() {
            this.close_maximized(cx);
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // CDXC:SessionChat 2026-11-20 WHY:
        // Cmd+Enter (Ctrl+Enter on Windows and Linux) also sends a typed message now, so with a draft in the box it sends the draft and never answers the notice: an urgent "stop" must not approve a command (security review of the dock approval rows).
        let draft_typed = this
            .input
            .as_ref()
            .is_some_and(|input| !input.read(cx).value().trim().is_empty());
        if this.snapshot["noticeVisible"] == true
            && this.snapshot["questionCard"]["busy"] != true
            && (secondary || (primary && !draft_typed))
            && !event.is_held
        {
            let notice = &this.snapshot["terminalNotice"];
            // No primary row (a y/n prompt's Yes, dialog_rows.rs) means Cmd+Enter answers nothing.
            let position = if primary {
                notice["primaryChoice"].as_u64().map(|index| index as usize)
            } else {
                notice["secondaryChoice"]
                    .as_u64()
                    .map(|index| index as usize)
            };
            let choice = notice["choices"]
                .as_array()
                .zip(position)
                .and_then(|(choices, position)| choices.get(position));
            // Click-only notice actions (Trust and Remember, Sign in, Rewind last message, etc.)
            // never claim Cmd+Enter so an attachment-only send still goes through.
            let has_action = primary
                && notice["actions"].as_array().is_some_and(|actions| {
                    actions.iter().any(|action| {
                        action["answer"].is_object()
                            && action["kind"] != "trustAndRemember"
                            && action["shortcutEligible"] != false
                    })
                });
            let standalone_dialog = notice["dialog"]["rows"]
                .as_array()
                .is_some_and(Vec::is_empty);
            if choice.is_some() || (has_action && !standalone_dialog) {
                this.invoke(
                    json!({"type":if primary {"noticePrimary"} else {"noticeSecondary"}}),
                    cx,
                );
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
            // A card whose rows are its buttons has no Cancel button any more (CDXC:SessionChat
            // 2026-10-27 in the chat core's terminal_prompts.rs), so Escape on a dialog with no
            // "No" row still closes it the way that button did.
            let dialog = &notice["dialog"];
            if secondary
                && notice["numbered"] == true
                && dialog["actions"]
                    .as_array()
                    .is_some_and(|actions| actions.iter().any(|action| action == "cancel"))
            {
                this.invoke(
                    json!({"type":"answer","answer":{"kind":"terminalDialog","dialogId":dialog["id"],"dialogAction":"cancel"}}),
                    cx,
                );
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
        }
        // The approval card's Allow and Deny carry these two keys as hints (approval.rs). As for
        // a notice, Cmd+Enter with a draft in the box sends the draft and never allows.
        if this.snapshot["questionCard"]["visible"] == true
            && this.snapshot["questionCard"]["loading"] != true
            && this.snapshot["questionCard"]["busy"] != true
            && this.snapshot["prompt"]["kind"] == "approval"
            && (secondary || (primary && !draft_typed))
            && !event.is_held
        {
            this.invoke(
                json!({"type":"answer","answer":{"kind":"approval","approvalSend":if primary {"1"} else {""}}}),
                cx,
            );
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if key.key == "up"
            && key.modifiers.alt
            && !key.modifiers.shift
            && !key.modifiers.control
            && !key.modifiers.platform
            && this.draft.trim().is_empty()
            && this.snapshot["queue"]["capabilities"]["canEdit"] == true
            && let Some(prompt) = this.snapshot["queue"]["prompts"]
                .as_array()
                .and_then(|prompts| prompts.iter().rev().find(|prompt| prompt["busy"] != true))
        {
            this.invoke(
                json!({"type":"removeQueue","promptId":prompt["id"],"edit":true}),
                cx,
            );
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        // Up recalls this chat's sent messages (CDXC:SessionChat 2026-11-13 in
        // packages/gx-chat-core/src/composer/history.rs): only in an empty box, or while an
        // unedited recalled message shows (`historyActive`; any edit clears it), so Up/Down keep
        // stepping once started. It never takes a queued message back; that is the queued
        // bubble's Unsend button.
        // CDXC:SessionChat 2026-11-14 DECISION: User: "when i have new text that i wrote inside
        // the composer, then pressing up while im at the top of the text shouldn't start showing
        // me older stuff". A typed or edited draft keeps Up and Down as plain caret movement (Up
        // on the first line goes to the start of the text); it is never replaced. Supersedes
        // the 2026-11-13 "caret at the very start of a draft" trigger.
        if (key.key == "up"
            && (this.draft.trim().is_empty() || this.snapshot["historyActive"] == true)
            || key.key == "down" && this.snapshot["historyActive"] == true)
            && !key.modifiers.shift
            && !key.modifiers.control
            && !key.modifiers.platform
            && (!key.modifiers.alt || this.draft.trim().is_empty())
        {
            this.invoke(json!({"type":"recallHistory","direction":key.key}), cx);
            cx.stop_propagation();
            window.prevent_default();
        } else if let Some(command) = super::edit_shortcuts::composer_line_command(key) {
            this.composer_line_edit(command, window, cx);
            cx.stop_propagation();
            window.prevent_default();
        } else if key.key == "tab"
            && !key.modifiers.alt
            && !key.modifiers.control
            && !key.modifiers.platform
            && tab_indents()
            && this.indent_with_tab(key.modifiers.shift, window, cx)
        {
            cx.stop_propagation();
            window.prevent_default();
        } else if key.key == "tab"
            && !key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.control
            && !key.modifiers.platform
            && !this.draft.trim().is_empty()
            && this.snapshot["queue"]["capabilities"]["canQueue"] == true
            && tab_queues()
        {
            this.send(true, window, cx);
            cx.stop_propagation();
            window.prevent_default();
        } else if key.key == "tab"
            && key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.control
            && !key.modifiers.platform
            && !tab_indents()
            && (!this.draft.trim().is_empty() || this.attachments_on_their_way())
            && this.snapshot["queue"]["capabilities"]["canStash"] == true
        {
            // CDXC:SessionChat 2026-12-30 DECISION:
            // User (Q3826): Shift+Tab stashes what's in the chat box straight into the queue as
            // paused (even when the agent is free), unless `chatTabIndents` is on — for people
            // with Tab indents on, there is no hotkey by default and Shift+Tab keeps unindenting.
            this.submit("stash", window, cx);
            cx.stop_propagation();
            window.prevent_default();
        } else if key.key == "escape" && !key.modifiers.shift && this.dismiss_compact_prompt(cx) {
            // Escape closes an open compact-before-sending prompt without interrupting the agent.
            cx.stop_propagation();
            window.prevent_default();
        } else if key.key == "escape" && !key.modifiers.shift && this.cancel_dictation(cx) {
            // Escape cancels Dictate's recording or transcription first (the recording is kept).
            cx.stop_propagation();
            window.prevent_default();
        } else if (key.key == "escape" && !key.modifiers.shift && this.unsend_on_escape(cx))
            || this.unsend_on_key(key, cx)
        {
            // A message still waiting out its Unsend comes back; the agent keeps working (unsend.rs).
            cx.stop_propagation();
            window.prevent_default();
        } else if (key.key == "tab" || key.key == "escape")
            && !key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.control
            && !key.modifiers.platform
            && this.draft.trim().is_empty()
            && this.next_message_shown()
        {
            // The suggested next message (gx-chat-core composer/next_message.rs): Tab puts it in
            // the box, Escape hides it.
            let action = if key.key == "tab" {
                "acceptNextMessage"
            } else {
                "dismissNextMessage"
            };
            this.invoke(json!({ "type": action }), cx);
            cx.stop_propagation();
            window.prevent_default();
        } else if key.key == "escape" && !key.modifiers.shift {
            // Shift+Esc opens the Commands panel (openCommandsPanelSecondKey), never an interrupt.
            // Held down it may just have closed a card (secret_panel.rs), which is no interrupt.
            if event.is_held {
            } else if this.maximized_window.is_some() {
                this.close_maximized(cx);
            } else {
                this.invoke(
                    json!({"type":"interrupt","confirm":confirm_escape_interrupt()}),
                    cx,
                );
            }
            cx.stop_propagation();
            window.prevent_default();
        } else if key.key == "enter" {
            let enter_sends = enter_sends();
            let plain = !key.modifiers.shift
                && !key.modifiers.alt
                && !key.modifiers.control
                && !key.modifiers.platform;
            if let Some(mode) = send_mode_for_enter(key) {
                if mode == "send" {
                    this.send(false, window, cx);
                } else {
                    this.submit(mode, window, cx);
                }
                cx.stop_propagation();
                window.prevent_default();
            } else if (if enter_sends {
                key.modifiers.shift
                    && !key.modifiers.alt
                    && !key.modifiers.control
                    && !key.modifiers.platform
            } else {
                plain
            }) && auto_list_on()
                && input.update(cx, |input, cx| auto_list(input, window, cx))
            {
                cx.stop_propagation();
                window.prevent_default();
            } else if !enter_sends && plain {
                // Plain Enter adds a new line; make sure the textarea isn't holding submit_on_enter
                // before GPUI falls through to TextareaState::enter.
                input.update(cx, |input, cx| input.set_submit_on_enter(false, cx));
            }
        } else if key.key == "tab"
            && !key.modifiers.alt
            && !key.modifiers.platform
            && !key.modifiers.control
        {
            if key.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    /// Session Inbox keyboard triage (Q4687): arrows move across visible Inbox rows, Enter opens
    /// the highlighted row, E marks read/dismisses, S opens Snooze, and Escape returns focus to
    /// the chat box. Every key reads its configured chord from Settings > Hotkeys.
    pub(super) fn inbox_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if cfg!(ghostex_web)
            && matches_configured_inbox_hotkey("focusSessionInbox", &event.keystroke)
        {
            return self.focus_inbox_from_hotkey(window, cx);
        }
        if cfg!(ghostex_web) && matches_configured_inbox_hotkey("openCatchUp", &event.keystroke) {
            return self.open_catch_up_from_hotkey(window, cx);
        }
        if self.board.inbox_focus.is_none() {
            return false;
        }
        let focused = self
            .board
            .inbox_focus_handle
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window));
        if !focused {
            self.board.inbox_focus = None;
            cx.notify();
            return false;
        }
        if event.keystroke.key == "escape"
            && !event.keystroke.modifiers.platform
            && !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
        {
            self.board.inbox_focus = None;
            self.focus_composer_from_hotkey(window, cx);
            return true;
        }
        // The rows as drawn, held in place while the pointer is over the list (inbox_hold.rs).
        let rows = self.inbox_rows_shown();
        if rows.is_empty() {
            self.board.inbox_focus = None;
            cx.notify();
            return false;
        }
        let limit = self.inbox_ping_limit();
        let visible_count = if self.expanded.contains("dock-rows:all") {
            rows.len()
        } else {
            rows.len().min(limit)
        };
        if visible_count == 0 {
            self.board.inbox_focus = None;
            cx.notify();
            return false;
        }
        for action_id in [
            "inboxNextItem",
            "inboxPreviousItem",
            "inboxOpenItem",
            "inboxSnooze",
            "inboxReply",
            "inboxOpenLink",
            "inboxMarkRead",
            // Last: a key someone gave another of these before it came keeps its job.
            "inboxOpenChat",
        ] {
            if matches_configured_inbox_hotkey(action_id, &event.keystroke) {
                return self.run_inbox_action(action_id, window, cx);
            }
        }
        false
    }

    /// One Inbox key on the highlighted row (`inbox_key_down`, and Cmd+Shift+P's Inbox rows
    /// through `run_inbox_hotkey_from_palette` in focused_chat_hotkeys.rs).
    pub(crate) fn run_inbox_action(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(current) = self.board.inbox_focus else {
            return false;
        };
        // The rows as drawn, held in place while the pointer is over the list (inbox_hold.rs).
        let rows = self.inbox_rows_shown();
        let limit = self.inbox_ping_limit();
        let visible_count = if self.expanded.contains("dock-rows:all") {
            rows.len()
        } else {
            rows.len().min(limit)
        };
        if visible_count == 0 {
            return false;
        }
        let index = current.min(visible_count - 1);
        if action_id == "inboxNextItem" {
            self.set_inbox_focus((index + 1) % visible_count);
            cx.notify();
            return true;
        }
        if action_id == "inboxPreviousItem" {
            self.set_inbox_focus((index + visible_count - 1) % visible_count);
            cx.notify();
            return true;
        }
        let snapshot = self.snapshot.clone();
        let row = rows.get(&snapshot, index);
        if action_id == "inboxOpenItem" {
            let key = row["key"].as_str().unwrap_or_default().to_string();
            if row["open"].is_object() && !row["notice"].is_object() {
                self.open_work_target(row["open"].clone(), window, cx);
            } else if row["settled"] != true && !key.is_empty() {
                self.open_dock_ask_modal(&key, window, cx);
            }
            return true;
        }
        if action_id == "inboxReply" {
            self.reply_to_row_from_key(row, window, cx);
            return true;
        }
        if action_id == "inboxOpenLink" {
            if let Some(command) = super::dock_ask_modal::row_link_command(row) {
                self.invoke(command, cx);
            } else if row["open"].is_object() {
                self.open_work_target(row["open"].clone(), window, cx);
            }
            return true;
        }
        if action_id == "inboxOpenChat" {
            let row = row.clone();
            self.open_sender_chat(&row, false, window, cx);
            return true;
        }
        if action_id == "inboxMarkRead" {
            // Only a row whose own clear answer is Seen: an ask's or a to-do's Dismiss never
            // goes on a key meant for reading.
            if row["dismiss"].is_object() && row["dismissLabel"].as_str() == Some("Seen") {
                self.invoke(row["dismiss"].clone(), cx);
            }
            return true;
        }
        if action_id == "inboxSnooze" {
            let snooze =
                super::option_menu::snooze_rows(&row["snooze"], Some("modals/settings/moon.svg"));
            if !snooze.is_empty() {
                let at = if self.inbox_in_panel() {
                    let panel = self.board.panel_bounds.get().origin;
                    gpui::point(panel.x + gpui::px(40.0), panel.y + gpui::px(80.0))
                } else {
                    let y = self.board.dock_top.get().unwrap_or(gpui::px(240.0));
                    gpui::point(gpui::px(360.0), y)
                };
                self.show_dock_row_menu(snooze, at, window, cx);
            }
            return true;
        }
        false
    }
}

/// Whether `keystroke` is one of the question keys (Next, Back, Answer Above and Below, Pick,
/// Note) as Settings > Hotkeys binds them.
pub(super) fn is_question_step_keystroke(keystroke: &gpui::Keystroke) -> bool {
    [
        "nextWaitingQuestion",
        "previousWaitingQuestion",
        "questionAnswerUp",
        "questionAnswerDown",
        "questionPick",
        "questionNote",
    ]
    .into_iter()
    .any(|action_id| matches_configured_inbox_hotkey(action_id, keystroke))
}

/// Whether `keystroke` matches the user's configured chord for `action_id` in Settings > Hotkeys
/// (including single keys like `up`, `down`, `enter`, `e`, `s`).
pub(crate) fn matches_configured_inbox_hotkey(
    action_id: &str,
    keystroke: &gpui::Keystroke,
) -> bool {
    let Some(chord) = crate::app::hotkeys::gpui_configured_hotkey_key(action_id) else {
        return false;
    };
    let chord = chord.trim().to_ascii_lowercase();
    if chord.is_empty() {
        return false;
    }
    let mut want_primary = false;
    let mut want_ctrl = false;
    let mut want_alt = false;
    let mut want_shift = false;
    let mut want_key: Option<&str> = None;
    for part in chord.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part {
            "cmd" | "meta" | "super" => want_primary = true,
            "ctrl" | "control" => want_ctrl = true,
            "alt" | "option" => want_alt = true,
            "shift" => want_shift = true,
            other => want_key = Some(other),
        }
    }
    let Some(want_key) = want_key else {
        return false;
    };
    let actual_key = keystroke.key.to_ascii_lowercase();
    let key_matches = actual_key == want_key
        || (want_key == "enter" && actual_key == "return")
        || (want_key == "escape" && actual_key == "esc");
    if !key_matches {
        return false;
    }
    let mac = chat_mac_keys();
    let (expect_platform, expect_control) = if mac {
        (want_primary, want_ctrl)
    } else {
        (false, want_primary || want_ctrl)
    };
    keystroke.modifiers.platform == expect_platform
        && keystroke.modifiers.control == expect_control
        && keystroke.modifiers.alt == want_alt
        && keystroke.modifiers.shift == want_shift
}

/// Settings > Chat > Send with (`chatEnterSends`); a missing key reads as its default, true
/// (Enter sends, Shift+Enter adds a new line). False makes Cmd+Enter (Ctrl+Enter on Linux and
/// Windows) send while Enter adds a new line.
pub(super) fn enter_sends() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatEnterSends")
        .and_then(serde_json::Value::as_bool)
        != Some(false)
}

/// The chord key for Send in tooltips and Send's popup.
pub(super) fn send_shortcut() -> &'static str {
    if enter_sends() { "enter" } else { "cmd+enter" }
}

/// The chord key for Interrupt & Send in Send's popup. On Linux and Windows in Ctrl+Enter-sends
/// mode, Ctrl+Enter sends normally so Interrupt & Send moves to Ctrl+Shift+Enter.
pub(super) fn interrupt_send_shortcut() -> &'static str {
    if !enter_sends() && !chat_mac_keys() {
        "ctrl+shift+enter"
    } else {
        "ctrl+enter"
    }
}

/// Settings > Chat > Auto List (`chatAutoList`); a missing key reads as its default, off.
/// Enter in a list line writes the next one's marker; whether it did.
pub(super) fn continue_list(
    input: &gpui::Entity<gpui_component::input::TextareaState>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    auto_list_on() && input.update(cx, |input, cx| auto_list(input, window, cx))
}

fn auto_list_on() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatAutoList")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

/// The new-line key on a list item in the chat box while Auto List is on: the core's edit
/// (`auto_list_newline`, gx-chat-core composer/auto_list.rs, where the user's words are) as one
/// undoable change. False leaves the key to add a plain new line (no list item, or a selection).
fn auto_list(
    input: &mut gpui_component::input::TextareaState,
    window: &mut Window,
    cx: &mut Context<gpui_component::input::TextareaState>,
) -> bool {
    let selected = input.selected_range();
    if !selected.is_empty() {
        return false;
    }
    let text = input.value();
    let Some(edit) =
        ghostex_gx_chat_core::composer::auto_list::auto_list_newline(&text, selected.start)
    else {
        return false;
    };
    input.set_selected_range(edit.start..edit.end, cx);
    input.replace(edit.text, window, cx);
    input.set_selected_range(edit.caret..edit.caret, cx);
    true
}

/// Settings > Chat > Tab to queue (`chatTabQueues`); a missing key reads as its default, on.
///
/// CDXC:SessionChat 2026-11-28 DECISION: User: a Settings > Chat Power User Flags toggle that
/// turns off Tab queueing in the chat box, on by default. Off, Tab with text in the box never
/// queues (and never sends): it does what it does in an empty box. The Send button's Queue row
/// then shows no Tab key and the placeholder drops "Tab to Queue" (`desktop_composer_placeholder`
/// in gx-chat-core composer/policy.rs). The phone has no Tab binding, so nothing changes there.
/// While Tab indents (`tab_indents`) it never queues either.
pub(in crate::app) fn tab_queues() -> bool {
    if tab_indents() {
        return false;
    }
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatTabQueues")
        .and_then(serde_json::Value::as_bool)
        != Some(false)
}

/// Settings > Chat Box > Tab indents (`chatTabIndents`); a missing key reads as its default, off.
///
/// CDXC:SessionChat 2026-12-29 WHY: the user's decision (GitHub #2261) is on `composer_min_lines` in
/// gx-chat-core composer/layout.rs. A box that keeps Tab for itself traps whoever works without a
/// mouse, and Escape interrupts the agent, so the way out is Tab's own: Shift+Tab takes an indent
/// away and leaves the box when there is none to take.
///
/// CDXC:SessionChat 2027-01-01 DECISION: the user picked "4 spaces, and Tab works in an empty box" for
/// GitHub #2261, with a setting for 2 or 4 spaces ("Put this setting under power user flags"):
/// `tab_indent`. Until then Tab was 2 spaces and left an empty box.
pub(super) fn tab_indents() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatTabIndents")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

/// One indent: Settings > Chat Box > Tab indents by (`chatTabIndentsTwoSpaces`), 4 spaces unless it
/// says 2.
pub(super) fn tab_indent() -> &'static str {
    let two = crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatTabIndentsTwoSpaces")
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    if two { "  " } else { "    " }
}

/// Settings > Agents > Claude Code > Suggested prompts (`claudePromptSuggestions`); a missing key
/// reads as its default, on. Off, the box shows no guess at once, before gxserver's next read of
/// the chat drops it (CDXC:SessionChat 2026-12-03 in server/src/agents/claude_prompt_suggestions.rs).
pub(super) fn prompt_suggestions_on() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("claudePromptSuggestions")
        .and_then(serde_json::Value::as_bool)
        != Some(false)
}

/// `sessionChatConfirmEscapeInterrupt`; a missing key reads as its default, on. The core decides
/// whether this Escape would stop the agent and so has to wait for a second one (send.rs,
/// `interrupt`).
fn confirm_escape_interrupt() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("sessionChatConfirmEscapeInterrupt")
        .and_then(serde_json::Value::as_bool)
        != Some(false)
}

/// Whether `key` sends the message in the box at once, without its Unsend wait: Settings > Chat >
/// Send right away with Cmd+Enter (`chatSkipUnsendKey`, off by default).
///
/// CDXC:SessionChat 2027-01-01 DECISION:
/// User: "please add a setting for unsend cmd + enter skip the unsend thingy (toggle under the
/// unsend timer thingy please)". Ctrl+Enter is Interrupt & Send on Windows and Linux, so there they
/// picked "Use Ctrl+Shift+Enter to skip" (Q4094); on a Mac it is Cmd+Enter. While Send with is
/// Cmd+Enter these keys send or interrupt already, so the setting is hidden and does nothing.
fn skips_unsend(key: &gpui::Keystroke) -> bool {
    let held = &key.modifiers;
    let chord = if chat_mac_keys() {
        held.platform && !held.control && !held.shift
    } else {
        held.control && held.shift && !held.platform
    };
    key.key == "enter"
        && chord
        && !held.alt
        && enter_sends()
        && super::unsend::wait_ms() > 0
        && crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("chatSkipUnsendKey")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
}

/// Which submit mode an Enter keystroke triggers (`"send"`, `"skipUnsend"` or `"interrupt"`), or
/// `None` when it should insert a newline.
fn send_mode_for_enter(key: &gpui::Keystroke) -> Option<&'static str> {
    if skips_unsend(key) {
        return Some("skipUnsend");
    }
    let enter_sends = enter_sends();
    let mac = chat_mac_keys();
    let ctrl_only = key.modifiers.control && !key.modifiers.alt && !key.modifiers.platform;
    let primary_only = primary_held(&key.modifiers)
        && !key.modifiers.shift
        && !key.modifiers.alt
        && !(key.modifiers.platform && key.modifiers.control);
    if !enter_sends && !mac && ctrl_only && key.modifiers.shift {
        // On Linux and Windows with Ctrl+Enter set to send, Ctrl+Shift+Enter keeps
        // Interrupt & Send available without clashing with normal Send.
        Some("interrupt")
    } else if ctrl_only && !key.modifiers.shift && (enter_sends || mac) {
        // Ctrl+Enter is Claude Code's own "send now" key in the terminal: on macOS in
        // both modes, and on Linux/Windows while Enter sends.
        Some("interrupt")
    } else if primary_only || (enter_sends && !key.modifiers.shift) {
        Some("send")
    } else {
        None
    }
}
