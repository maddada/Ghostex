use super::state::NativeChatView;
use gpui::{Context, EntityInputHandler as _, Focusable as _, Window};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};

thread_local! {
    /// The terminal kill buffer Ctrl+U and Ctrl+K (Ctrl+Shift+K on Windows and Linux) fill and
    /// Ctrl+Y pastes back.
    static KILL_BUFFER: RefCell<String> = const { RefCell::new(String::new()) };
    /// Set while a background keystroke is being replayed into the focused composer.
    static REPLAYING: Cell<bool> = const { Cell::new(false) };
    /// Set while `composer_background_key` runs the composer's own Enter handling for a
    /// background Enter (`composer_key_down` reads it through `forwarding_background_enter`).
    static FORWARDING_ENTER: Cell<bool> = const { Cell::new(false) };
}

/// Whether the key being handled is a background Enter that `composer_background_key` already
/// focused the composer for and is now running through the composer's own Enter handling.
pub(super) fn forwarding_background_enter() -> bool {
    FORWARDING_ENTER.with(Cell::get)
}

/// The text a keystroke types when it is not a chord: what the platform would insert through the IME path.
pub(crate) fn typed_text(keystroke: &gpui::Keystroke) -> Option<&str> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform || modifiers.control || modifiers.function {
        return None;
    }
    let text = keystroke.key_char.as_deref()?;
    if text.is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    Some(text)
}

/// Focuses the text field whose focus handle is `field` and dispatches `keystroke` again on the
/// next turn, so the field's own bindings and key listeners handle it exactly as if it had been
/// focused when the key was pressed.
fn focus_and_replay(
    field: &gpui::FocusHandle,
    keystroke: &gpui::Keystroke,
    window: &mut Window,
    cx: &mut Context<NativeChatView>,
) {
    field.focus(window, cx);
    let replay = keystroke.clone();
    window.defer(cx, move |window, cx| {
        REPLAYING.with(|flag| flag.set(true));
        window.dispatch_keystroke(replay, cx);
        REPLAYING.with(|flag| flag.set(false));
    });
}

fn platform() -> &'static str {
    if super::keyboard::chat_mac_keys() {
        "mac"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

/// Byte range of the logical line `caret` sits on.
fn line_bounds(text: &str, caret: usize) -> (usize, usize) {
    let start = text[..caret].rfind('\n').map_or(0, |index| index + 1);
    let end = text[caret..]
        .find('\n')
        .map_or(text.len(), |index| caret + index);
    (start, end)
}

/// A VS Code line command the composer answers itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ComposerLineCommand {
    MoveUp,
    MoveDown,
    CopyUp,
    CopyDown,
    Delete,
    ExpandSelection,
    /// Tab while Tab indents (`tab_indents` in keyboard.rs): spaces at the caret, or the selected
    /// lines or the caret's list item moved in as a whole.
    Indent,
    /// Shift+Tab: one indent off every selected line. No edit when none has one.
    Outdent,
}

/// The terminal editing chords the composer answers itself, as the command
/// `composer_terminal_edit` takes: Ctrl+U, Ctrl+Y and Ctrl+K, which is Ctrl+Shift+K on Windows and
/// Linux because plain Ctrl+K opens the search there (CDXC:SessionChat 2026-12-25 DECISION on
/// `terminal_shortcut` in packages/gx-chat-core/src/composer/keys.rs).
pub(super) fn composer_terminal_chord(keystroke: &gpui::Keystroke) -> Option<&'static str> {
    let modifiers = keystroke.modifiers;
    if !modifiers.control || modifiers.alt || modifiers.platform {
        return None;
    }
    match (keystroke.key.as_str(), modifiers.shift) {
        ("u", false) => Some("killLineLeft"),
        ("k", shift) if shift != super::keyboard::chat_mac_keys() => Some("killLineRight"),
        ("y", false) => Some("yank"),
        _ => None,
    }
}

/// Option+Up/Down move the selected lines, Option+Shift+Up/Down copy them, Cmd+L selects the line
/// (Ctrl+L on Windows and Linux) and on a Mac Cmd+Shift+K deletes them.
///
/// CDXC:SessionChat 2026-12-25 DECISION:
/// User: in the GPUI chat composer, Option+Up/Down move the current line and Option+Shift+Up/Down duplicate it, exactly as in VS Code, plus the other popular VS Code line hotkeys (2026-09-24). On Windows and Linux Delete Line gave up its Ctrl+Shift+K, which the user picked for deleting to the end of the line when Ctrl+K became the search; it has no key there.
/// SEE-ALSO: the React composer's table is the key handler in `session-chat-lexical-input.tsx` and `moveComposerLines` / `COMPOSER_EDITOR_COMMANDS` in `session-chat-lexical/commands.ts`; `line_edit` mirrors those edits.
pub(super) fn composer_line_command(keystroke: &gpui::Keystroke) -> Option<ComposerLineCommand> {
    let modifiers = keystroke.modifiers;
    let primary =
        super::keyboard::primary_held(&modifiers) && !(modifiers.platform && modifiers.control);
    match keystroke.key.as_str() {
        "up" | "down" if modifiers.alt && !modifiers.control && !modifiers.platform => {
            let down = keystroke.key == "down";
            Some(match (modifiers.shift, down) {
                (false, false) => ComposerLineCommand::MoveUp,
                (false, true) => ComposerLineCommand::MoveDown,
                (true, false) => ComposerLineCommand::CopyUp,
                (true, true) => ComposerLineCommand::CopyDown,
            })
        }
        "l" if primary && !modifiers.alt && !modifiers.shift => {
            Some(ComposerLineCommand::ExpandSelection)
        }
        "k" if primary && !modifiers.alt && modifiers.shift && super::keyboard::chat_mac_keys() => {
            Some(ComposerLineCommand::Delete)
        }
        _ => None,
    }
}

/// A line command's text change and the selection afterwards, as byte offsets.
#[derive(Debug, PartialEq)]
struct LineEdit {
    replace: Option<(std::ops::Range<usize>, String)>,
    select: std::ops::Range<usize>,
}

/// Byte range of the whole lines the selection touches, without the final newline. A selection
/// that ends right after a newline does not include the line below it.
fn selected_lines(text: &str, start: usize, end: usize) -> (usize, usize) {
    let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
    let last = if end > start && text.as_bytes()[end - 1] == b'\n' {
        end - 1
    } else {
        end
    };
    let line_end = text[last..]
        .find('\n')
        .map_or(text.len(), |index| last + index);
    (line_start, line_end)
}

fn line_edit(
    text: &str,
    selection: std::ops::Range<usize>,
    command: ComposerLineCommand,
    one_indent: &str,
) -> Option<LineEdit> {
    let (sel_start, sel_end) = (selection.start, selection.end);
    let (start, end) = selected_lines(text, sel_start, sel_end);
    let lines = &text[start..end];
    let shifted =
        |delta: isize| sel_start.saturating_add_signed(delta)..sel_end.saturating_add_signed(delta);
    match command {
        ComposerLineCommand::CopyDown => Some(LineEdit {
            replace: Some((end..end, format!("\n{lines}"))),
            select: shifted((end + 1 - start) as isize),
        }),
        ComposerLineCommand::CopyUp => Some(LineEdit {
            replace: Some((start..start, format!("{lines}\n"))),
            select: shifted(0),
        }),
        ComposerLineCommand::MoveDown if end < text.len() => {
            let boundary = text[end + 1..]
                .find('\n')
                .map_or(text.len(), |index| end + 1 + index);
            let following = &text[end + 1..boundary];
            Some(LineEdit {
                replace: Some((start..boundary, format!("{following}\n{lines}"))),
                select: shifted(following.len() as isize + 1),
            })
        }
        ComposerLineCommand::MoveUp if start > 0 => {
            let previous_start = text[..start - 1].rfind('\n').map_or(0, |index| index + 1);
            let previous = &text[previous_start..start - 1];
            Some(LineEdit {
                replace: Some((previous_start..end, format!("{lines}\n{previous}"))),
                select: shifted(previous_start as isize - start as isize),
            })
        }
        ComposerLineCommand::MoveUp | ComposerLineCommand::MoveDown => None,
        ComposerLineCommand::Delete => {
            let from = if end == text.len() && start > 0 {
                start - 1
            } else {
                start
            };
            let to = (end + 1).min(text.len());
            (from < to).then(|| LineEdit {
                replace: Some((from..to, String::new())),
                select: from..from,
            })
        }
        ComposerLineCommand::ExpandSelection => {
            let mut next_end = (end + 1).min(text.len());
            if sel_start == start && sel_end == next_end && next_end < text.len() {
                next_end = text[next_end..]
                    .find('\n')
                    .map_or(text.len(), |index| next_end + index + 1);
            }
            Some(LineEdit {
                replace: None,
                select: start..next_end,
            })
        }
        ComposerLineCommand::Indent
            if selection.is_empty()
                && !ghostex_gx_chat_core::composer::auto_list::caret_in_list_item(
                    text, sel_start,
                ) =>
        {
            Some(LineEdit {
                replace: Some((sel_start..sel_start, one_indent.to_owned())),
                select: shifted(one_indent.len() as isize),
            })
        }
        ComposerLineCommand::Indent | ComposerLineCommand::Outdent => {
            let mut changed = String::new();
            let mut select = selection.clone();
            let mut at = start;
            for (index, line) in lines.split('\n').enumerate() {
                if index > 0 {
                    changed.push('\n');
                }
                // The selection's ends move with the text they stand in.
                if command == ComposerLineCommand::Indent {
                    if !line.is_empty() {
                        changed.push_str(one_indent);
                        for (end, was) in
                            [(&mut select.start, sel_start), (&mut select.end, sel_end)]
                        {
                            if was >= at {
                                *end += one_indent.len();
                            }
                        }
                    }
                    changed.push_str(line);
                } else {
                    let indent = if line.starts_with('\t') {
                        1
                    } else {
                        line.len() - line.trim_start_matches(' ').len()
                    };
                    let removed = indent.min(one_indent.len());
                    for (end, was) in [(&mut select.start, sel_start), (&mut select.end, sel_end)] {
                        *end -= was.saturating_sub(at).min(removed);
                    }
                    changed.push_str(&line[removed..]);
                }
                at += line.len() + 1;
            }
            (changed != lines).then(|| LineEdit {
                replace: Some((start..end, changed)),
                select,
            })
        }
    }
}

/// What Cmd+C / Cmd+X put on the clipboard and the range Cmd+X removes. With nothing selected
/// that is the caret's whole line plus its newline.
///
/// CDXC:SessionChat 2026-09-24 DECISION:
/// User: with nothing selected, Cmd+X in the chat composer cuts the line the caret is in and Cmd+C copies it, as in VS Code. GPUI only: the user no longer uses the React composer.
fn clipboard_range(
    text: &str,
    selection: std::ops::Range<usize>,
) -> Option<(String, std::ops::Range<usize>)> {
    if !selection.is_empty() {
        return Some((text[selection.clone()].to_owned(), selection));
    }
    if text.is_empty() {
        return None;
    }
    let (start, end) = selected_lines(text, selection.start, selection.end);
    let Some(LineEdit {
        replace: Some((removed, _)),
        ..
    }) = line_edit(text, selection, ComposerLineCommand::Delete, "")
    else {
        return None;
    };
    Some((format!("{}\n", &text[start..end]), removed))
}

impl NativeChatView {
    pub(super) fn composer_copy(
        &mut self,
        _: &gpui_component::input::Copy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_clipboard(false, window, cx);
    }

    pub(super) fn composer_cut(
        &mut self,
        _: &gpui_component::input::Cut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_clipboard(true, window, cx);
    }

    /// Cmd+C and Cmd+X in the composer: the selection, or the caret's line when nothing is
    /// selected, with the copy feedback every copy in the app gives.
    fn composer_clipboard(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self
            .input
            .clone()
            .filter(|input| input.read(cx).focus_handle(cx).is_focused(window))
        else {
            // A transcript selection Broadcast mode masked copies its real text (selection_bar.rs).
            if !cut && self.copy_real_transcript_selection(window, cx) {
                cx.stop_propagation();
                return;
            }
            cx.propagate();
            return;
        };
        cx.stop_propagation();
        let (text, selection) = {
            let input = input.read(cx);
            (input.value().to_string(), input.selected_range())
        };
        if selection.end > text.len()
            || !text.is_char_boundary(selection.start)
            || !text.is_char_boundary(selection.end)
        {
            return;
        }
        let Some((copied, removed)) = clipboard_range(&text, selection) else {
            return;
        };
        crate::app::helpers::gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(copied), cx);
        if cut {
            let utf16 = |offset: usize| text[..offset].encode_utf16().count();
            input.update(cx, |input, cx| {
                input.replace_text_in_range(
                    Some(utf16(removed.start)..utf16(removed.end)),
                    "",
                    window,
                    cx,
                );
            });
        }
    }

    /// Which Edit menu commands the chat can act on this frame. GPUI enables a menu item only
    /// while a handler for its action sits on the focus path, so the handlers are registered
    /// only when they would act; a focus, draft, field or transcript selection change redraws
    /// the chat.
    pub(super) fn edit_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> ChatEditMenu {
        let draft = self.composer_focused && !self.draft.is_empty();
        let field = self.focused_field_selection(window, cx);
        let field_selection = field == Some(true);
        // A focused text field takes Copy itself, so a transcript selection left over from
        // before counts only while no field has focus. The selection check walks every
        // transcript text block, so it runs only while the menu can reach this view at all.
        // A card's masked field copies the window's selection instead (secret_request.rs
        // `copy_selection_over_secret_field`).
        let over_secret_field = field == Some(false)
            && self.secret_field_focused(window, cx)
            && gpui_component::TextSelection::has_selection(window, cx);
        ChatEditMenu {
            copy: draft
                || field_selection
                || over_secret_field
                || (!self.composer_focused
                    && field.is_none()
                    && self.surface_focus.contains_focused(window, cx)
                    && gpui_component::TextSelection::has_selection(window, cx)),
            cut: draft || field_selection,
            text_field: self.composer_focused || field.is_some(),
        }
    }

    /// The focused chat text field other than the composer (the note, a question's answer or
    /// form field, the transcript search, Files & Links, a terminal dialog or the terminal picker), and whether
    /// it has a selection to copy or cut.
    fn focused_field_selection(&self, window: &Window, cx: &gpui::App) -> Option<bool> {
        use gpui_component::input::{InputState, TextareaState};
        let line = |input: &gpui::Entity<InputState>| {
            let input = input.read(cx);
            input
                .focus_handle(cx)
                .is_focused(window)
                .then(|| !input.selected_range().is_empty())
        };
        let lines = |input: &gpui::Entity<TextareaState>| {
            let input = input.read(cx);
            input
                .focus_handle(cx)
                .is_focused(window)
                .then(|| !input.selected_range().is_empty())
        };
        let dialog = self
            .terminal_dialog_input
            .iter()
            .find_map(|dialog| match &dialog.field {
                super::terminal_dialog::TerminalDialogField::Line(input) => line(input),
                super::terminal_dialog::TerminalDialogField::Lines(input) => lines(input),
            });
        self.note_input
            .iter()
            .chain(self.answer_input.iter().map(|(_, input)| input))
            .chain(self.async_answer_input.iter().map(|(_, input)| input))
            .chain(self.form_inputs.values().map(|entry| &entry.input))
            .chain(self.board.topic_edit.iter().map(|(input, _)| input))
            .find_map(lines)
            .or_else(|| {
                self.search_input
                    .iter()
                    .chain(self.inbox_search_input())
                    .chain(self.files_links_input.iter())
                    .chain(self.boost_filter.iter())
                    .chain(self.sign_in_code.field.iter().map(|(_, input, _)| input))
                    .chain(self.secret_fields())
                    .chain(
                        self.terminal_picker_input
                            .iter()
                            .map(|picker| &picker.input),
                    )
                    .find_map(line)
            })
            .or(dialog)
    }

    /// Runs a VS Code line command on the composer as one undoable edit.
    pub(super) fn composer_line_edit(
        &mut self,
        command: ComposerLineCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(input) = self.input.clone() else {
            return false;
        };
        let (text, selection) = {
            let input = input.read(cx);
            (input.value().to_string(), input.selected_range())
        };
        if selection.end > text.len()
            || !text.is_char_boundary(selection.start)
            || !text.is_char_boundary(selection.end)
        {
            return false;
        }
        let Some(edit) = line_edit(&text, selection, command, super::keyboard::tab_indent()) else {
            return false;
        };
        input.update(cx, |input, cx| {
            if let Some((range, insert)) = &edit.replace {
                let utf16 = |offset: usize| text[..offset].encode_utf16().count();
                input.replace_text_in_range(
                    Some(utf16(range.start)..utf16(range.end)),
                    insert,
                    window,
                    cx,
                );
            }
            input.set_selected_range(edit.select, cx);
        });
        true
    }

    /// The chords of `composer_terminal_chord` in the composer. Returns whether the draft changed.
    ///
    /// CDXC:SessionChat 2026-09-18 SEE-ALSO:
    /// `sessionChatTerminalShortcut` (`packages/core-ui/chat/session-chat-edit-shortcuts.ts`) is the
    /// same chord table; the kill buffer is this renderer's own, the way React keeps one per
    /// composer.
    pub(super) fn composer_terminal_edit(&mut self, command: &str, cx: &mut Context<Self>) -> bool {
        let Some(input) = self.input.clone() else {
            return false;
        };
        let selection = input.read(cx).selected_range();
        let start = selection.start.min(self.draft.len());
        let end = selection.end.max(start).min(self.draft.len());
        if !self.draft.is_char_boundary(start) || !self.draft.is_char_boundary(end) {
            return false;
        }
        let (from, to) = match command {
            "killLineLeft" => (line_bounds(&self.draft, start).0, end),
            "killLineRight" => {
                let line_end = line_bounds(&self.draft, end).1;
                if start == line_end && line_end < self.draft.len() {
                    // Already at the end of the line: the key joins the next one, as a terminal does.
                    (start, line_end + 1)
                } else {
                    (start, line_end)
                }
            }
            "yank" => (start, end),
            _ => return false,
        };
        let insert = if command == "yank" {
            KILL_BUFFER.with(|buffer| buffer.borrow().clone())
        } else {
            String::new()
        };
        if from == to && insert.is_empty() {
            return false;
        }
        if command != "yank" {
            KILL_BUFFER.with(|buffer| *buffer.borrow_mut() = self.draft[from..to].to_owned());
        }
        let next = format!("{}{insert}{}", &self.draft[..from], &self.draft[to..]);
        let caret = next[..from + insert.len()].encode_utf16().count();
        self.insert_prompt(&next, cx);
        self.input_caret = Some(caret);
        true
    }

    /// Caret arrows and editing chords pressed while only the chat background holds focus.
    ///
    /// CDXC:SessionChat 2026-09-18 SEE-ALSO:
    /// The rules are the user's 2026-09-06 and 2026-09-07 decisions in
    /// `session-chat-caret-navigation.ts` and `session-chat-edit-shortcuts.ts`, reached here through
    /// `nativeComposerKeyIntent`. GPUI has no DOM to re-target, so the composer takes focus and the
    /// keystroke is replayed into it instead of each command being reimplemented.
    pub(super) fn composer_background_key(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if REPLAYING.with(Cell::get) || self.catch_up_keeps_keys(window, cx) {
            return false;
        }
        /*
        CDXC:SessionChat 2026-09-24 DECISION:
        User: Cmd+F focuses the find bar, and while the bar is shown typing goes to it until Escape or its close button, then the chat box receives input again. The find bar is the background typing target while it is open, through this same path.
        */
        let composer_focused = self
            .input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if !composer_focused && let Some(search) = self.search_input.clone() {
            return self.background_key_into(&search, keystroke, window, cx);
        }
        let Some(input) = self.input.clone() else {
            return false;
        };
        let modifiers = keystroke.modifiers;
        /*
        CDXC:SessionChat 2026-09-22 DECISION:
        User: the GPUI chat view puts typed input into the text box automatically, like the React composer did; clicking outside the text box and then typing writes into the composer where the caret was last set.
        The composer keeps its caret across blur, so focusing it and inserting the keystroke's text lands the character there; the IME path cannot do it because the platform input handler only follows focus on the next paint.
        Enter keeps its view-level meaning from React (send, Shift+Enter newline, Option+Enter compact and send) by running the composer's own Enter handling once the composer has focus.
        */
        if keystroke.key == "enter" && !modifiers.platform && !modifiers.control {
            if modifiers.shift {
                // The composer's key handling leaves Shift+Enter to the input's own newline, which a replay never reaches.
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.replace_text_in_range(None, "\n", window, cx);
                });
            } else {
                /*
                CDXC:SessionChat 2026-12-03 WHY:
                GitHub #1065: the composer just took focus here but has not painted focused yet,
                so `composer_key_down` sent this Enter straight back to this function, which
                called `composer_key_down` again, until the main thread ran out of stack and
                Ghostex crashed (Enter in an agent chat right after a focus handoff or chat view
                switch). The flag lets `composer_key_down` run the focused composer's Enter
                (send, compact, suggestions, notices) for this one forwarded key.
                */
                input.read(cx).focus_handle(cx).focus(window, cx);
                FORWARDING_ENTER.with(|flag| flag.set(true));
                self.composer_bound_key("enter", window, cx);
                FORWARDING_ENTER.with(|flag| flag.set(false));
            }
            self.invalidate_composer_for_focus(window, cx);
            return true;
        }
        if let Some(text) = typed_text(keystroke) {
            let text = text.to_owned();
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace_text_in_range(None, &text, window, cx);
            });
            // NativeChatView is rendered via `.cached(...)`, so focusing its Textarea must
            // invalidate the cached view so Textarea::paint installs its PlatformInputHandler
            // before the next keystroke arrives.
            self.invalidate_composer_for_focus(window, cx);
            return true;
        }
        let event = json!({
            "key": keystroke.key, "alt": modifiers.alt, "control": modifiers.control,
            "platform": modifiers.platform, "shift": modifiers.shift,
        });
        let intent = self.runtime.as_ref().and_then(|runtime| {
            runtime.query(
                "composerKeyIntent",
                vec![event, Value::String(platform().to_owned())],
                std::time::Duration::from_millis(40),
            )
        });
        // A busy runtime answers nothing in time; the key then behaves as it did before.
        if !intent.is_some_and(|intent| intent.is_object()) {
            return false;
        }
        focus_and_replay(&input.read(cx).focus_handle(cx), keystroke, window, cx);
        self.invalidate_composer_for_focus(window, cx);
        true
    }

    /// While a secret request card is open, a keystroke bound for the chat box that the user did
    /// not click into it for (no field of this chat has focus, or the box got it from a hotkey or
    /// handoff and has not handed it on yet) is typed into the oldest open card's masked field
    /// instead, so a secret can never land in the chat box and be sent (#648). The chat box the
    /// user clicked into keeps its typing (CDXC:Secrets 2026-11-19 in secret_request.rs). Escape
    /// keeps its meaning (interrupt) and chords the field does not edit with pass through.
    pub(super) fn secret_card_key(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if REPLAYING.with(Cell::get) {
            return false;
        }
        if self.background_key_for_card(keystroke, window, cx) {
            return true;
        }
        if keystroke.key == "escape" {
            return false;
        }
        let Some(secret) = self.open_secret_field() else {
            return false;
        };
        if self.key_under_card(keystroke, window, cx) {
            return true;
        }
        if self.secret_request_inputs.keyboard.under_card {
            return false;
        }
        let composer_focused = self
            .input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if composer_focused && self.secret_request_inputs.composer_chosen {
            return false;
        }
        if !composer_focused && self.chat_text_field_focused(window, cx) {
            return false;
        }
        self.background_key_into(&secret, keystroke, window, cx)
    }

    /// Background typing into a single-line chat field (the find bar): typed text lands at its
    /// caret, and Enter, Escape, the arrows, deletion and editing chords are replayed into it so
    /// the field's own key handling (next/previous match, close) answers them.
    fn background_key_into(
        &mut self,
        field: &gpui::Entity<gpui_component::input::InputState>,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(text) = typed_text(keystroke) {
            let text = text.to_owned();
            field.update(cx, |field, cx| {
                field.focus(window, cx);
                field.replace_text_in_range(None, &text, window, cx);
            });
            return true;
        }
        let modifiers = keystroke.modifiers;
        let navigation = matches!(
            keystroke.key.as_str(),
            "enter"
                | "escape"
                | "backspace"
                | "delete"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
        );
        let edit_chord = (modifiers.platform || modifiers.control)
            && matches!(keystroke.key.as_str(), "a" | "c" | "v" | "x" | "z");
        if !navigation && !edit_chord {
            return false;
        }
        focus_and_replay(&field.read(cx).focus_handle(cx), keystroke, window, cx);
        true
    }

    /// Whether any text field inside this chat pane holds GPUI focus: the composer, the Cmd+F
    /// find field, the session note, question answers, a question form's boxes or the terminal
    /// dialog field.
    ///
    /// CDXC:SessionChat 2026-09-22 WHY:
    /// Background typing sends keys to the composer only when no chat field is focused. Checking
    /// just the composer made every other field (the Cmd+F find bar first) lose its typing to the
    /// composer; every in-pane text field must be listed here.
    /// CDXC:Dictate 2026-11-10 WHY: the question form's boxes were missing here. The desktop's pane frame hands the keyboard to the chat box on every press inside the chat (`render_agents_session_chat_body_frame`), and that queued focus lands unless one of these fields holds the keyboard, so pressing the microphone with the caret in a form's note moved the caret to the chat box before Dictate looked for it, and the words went to the chat box. A press on anything that takes no focus of its own (the microphone, a choice, a button) now leaves the caret in the form box, as it does for the note and the answer fields.
    pub(crate) fn chat_text_field_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.input
            .iter()
            .chain(self.note_input.iter())
            .chain(self.answer_input.iter().map(|(_, input)| input))
            .chain(self.async_answer_input.iter().map(|(_, input)| input))
            .chain(self.form_inputs.values().map(|entry| &entry.input))
            .map(|input| input.focus_handle(cx))
            .chain(self.search_input.iter().map(|input| input.focus_handle(cx)))
            .chain(self.inbox_search_input().map(|input| input.focus_handle(cx)))
            .chain(
                self.files_links_input
                    .iter()
                    .chain(self.boost_filter.iter())
                    .chain(self.sign_in_code.field.iter().map(|(_, input, _)| input))
                    .map(|input| input.focus_handle(cx)),
            )
            .chain(
                self.terminal_dialog_input
                    .iter()
                    .map(|dialog| dialog.field.focus_handle(cx)),
            )
            .chain(self.terminal_picker_focus_handle(cx))
            .chain(self.secret_fields().map(|input| input.focus_handle(cx)))
            // The Work panel's Topic being rewritten (work_topic.rs).
            .chain(
                self.board
                    .topic_edit
                    .iter()
                    .map(|(input, _)| input.focus_handle(cx)),
            )
            .any(|focus| focus.is_focused(window))
            || self.terminal_dialog_key_focus.is_focused(window)
            // The "Ask for changes" box under Catch up's Live page (app/page_change_box.rs).
            || self.board.catch_up_page.change_box.has_keyboard(window, cx)
    }
}

impl NativeChatView {
    /// A chat text field other than the chat box and the picker's own search field holds the
    /// keyboard (the Topic, the find bar, a note, a form box, a dialog field).
    pub(super) fn other_chat_text_field_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        let own = self
            .input
            .iter()
            .map(|input| input.focus_handle(cx))
            .chain(self.terminal_picker_focus_handle(cx))
            .any(|focus| focus.is_focused(window));
        !own && self.chat_text_field_focused(window, cx)
    }
}

/// What the chat answers in the app's Edit menu this frame (`NativeChatView::edit_menu`).
#[derive(Clone, Copy)]
#[cfg_attr(ghostex_web, allow(dead_code))] // the web page has no app menu
pub(super) struct ChatEditMenu {
    copy: bool,
    cut: bool,
    /// Paste and Select All act on the focused composer or other chat text field.
    text_field: bool,
}

/// Edit › Cut, Copy, Paste and Select All (`app/helpers/os_cli/main_menus.rs`), forwarded as the
/// input actions Cmd+X, Cmd+C, Cmd+V and Cmd+A dispatch, so the composer, the chat's other text
/// fields and the transcript (gpui-component's `Root` copies the window selection) answer them
/// the same way. The web page has no app menu.
pub(super) trait ChatEditMenuActions: gpui::InteractiveElement + Sized {
    #[cfg(ghostex_web)]
    fn chat_edit_menu_actions(self, _: ChatEditMenu) -> Self {
        self
    }

    #[cfg(not(ghostex_web))]
    fn chat_edit_menu_actions(self, menu: ChatEditMenu) -> Self {
        use crate::app::actions::{
            GpuiEditMenuCopy, GpuiEditMenuCut, GpuiEditMenuPaste, GpuiEditMenuSelectAll,
        };
        use gpui_component::input;
        fn forward<A: gpui::Action + Default>(window: &mut Window, cx: &mut gpui::App) {
            window.dispatch_action(Box::new(A::default()), cx);
        }
        let mut this = self;
        if menu.copy {
            this = this
                .on_action(|_: &GpuiEditMenuCopy, window, cx| forward::<input::Copy>(window, cx));
        }
        if menu.cut {
            this =
                this.on_action(|_: &GpuiEditMenuCut, window, cx| forward::<input::Cut>(window, cx));
        }
        if menu.text_field {
            this = this
                .on_action(|_: &GpuiEditMenuPaste, window, cx| forward::<input::Paste>(window, cx))
                .on_action(|_: &GpuiEditMenuSelectAll, window, cx| {
                    forward::<input::SelectAll>(window, cx)
                });
        }
        this
    }
}
impl<T: gpui::InteractiveElement> ChatEditMenuActions for T {}
