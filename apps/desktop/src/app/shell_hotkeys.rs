//! The Settings > Hotkeys rows that run an app action directly (paste, find, zoom, close, new
//! window, Focus mode, terminal copy and select all, browser history and reload, and the shell's
//! own copy of the sidebar, view panel, new tab, split and pane-focus keys), bound at the chords
//! Settings gives them and bound again after every save: the normal binding outside a terminal,
//! the Terminal focused one inside it.
//!
//! CDXC:Hotkeys 2026-10-27 WHY:
//! These keys were literal bindings in main.rs and the terminal, so Settings could neither move nor clear them and, on Windows and Linux, Ctrl+W, Ctrl+D, Ctrl+F, Ctrl+T and Ctrl+V never reached the terminal (issue #315). They stay bound to their own actions rather than `RunConfiguredGhostexHotkey`, at the same chords by default, so macOS behaves exactly as before; only the chords now come from the hotkey catalog and the saved settings (CDXC:Hotkeys 2026-10-27 DECISION in packages/settings-catalog/src/hotkey_definitions.rs).
//! SEE-ALSO: packages/settings-catalog/tests/platform_hotkeys.rs reads `SHELL_HOTKEY_ACTIONS` from this file to pin which action each row runs.

use crate::app::actions::*;
use crate::app::hotkeys::*;
use crate::prelude::*;
use crate::shared_settings;
use crate::terminal_element;

/// The catalog id each app action follows, in the order main.rs bound them. The `shellAction`
/// rows exist only for this; the others are catalog hotkeys whose `RunConfiguredGhostexHotkey`
/// binding wins at the same chord, with the action here as its fallback.
const SHELL_HOTKEY_ACTIONS: &[(&str, fn() -> Box<dyn Action>)] = &[
    ("openBrowserHistory", || Box::new(OpenBrowserHistory)),
    ("reloadBrowserPage", || Box::new(ReloadFocusedBrowser)),
    ("toggleAnnotate", || Box::new(ToggleAnnotate)),
    ("pasteIntoTerminal", || Box::new(PasteIntoFocusedTerminal)),
    ("findInFocusedView", || Box::new(FindInFocusedTerminal)),
    ("findNextInBrowser", || Box::new(FindNextInFocusedBrowser)),
    ("findPreviousInBrowser", || {
        Box::new(FindPreviousInFocusedBrowser)
    }),
    ("zoomInFocusedView", || Box::new(ZoomInFocusedSurface)),
    ("zoomOutFocusedView", || Box::new(ZoomOutFocusedSurface)),
    ("resetFocusedViewZoom", || Box::new(ResetFocusedSurfaceZoom)),
    ("closeFocusedSurface", || Box::new(CloseFocusedSurface)),
    ("toggleSidebarCollapsed", || {
        Box::new(ToggleGpuiSidebarCollapsed)
    }),
    ("toggleViewPanel", || Box::new(ToggleViewPanel)),
    ("sleepFocusedSessionSecondKey", || {
        Box::new(SleepFocusedSession)
    }),
    ("createSession", || Box::new(NewTerminalTab)),
    ("openNewWindow", || Box::new(NewGhostexGpuiWindow)),
    ("splitMore", || Box::new(SplitFocusedTerminalRight)),
    ("splitMoreDown", || Box::new(SplitFocusedTerminalDown)),
    ("openBrowserPane", || Box::new(NewBrowserTab)),
    ("toggleAgentsFocusMode", || Box::new(ToggleAgentsFocusMode)),
    ("mergeAllTabs", || Box::new(MergeAllTabs)),
    ("focusLeft", || Box::new(FocusWorkspaceLeft)),
    ("focusRight", || Box::new(FocusWorkspaceRight)),
    ("focusUp", || Box::new(FocusWorkspaceUp)),
    ("focusDown", || Box::new(FocusWorkspaceDown)),
    ("terminalCopy", || {
        Box::new(terminal_element::TerminalCopyHotkey)
    }),
    ("terminalSelectAll", || {
        Box::new(terminal_element::TerminalSelectAllHotkey)
    }),
];

fn key_binding(
    keystroke: &str,
    action: Box<dyn Action>,
    context: Option<&str>,
    cx: &gpui::App,
) -> Option<KeyBinding> {
    if !gpui_runtime_keystroke_parses(keystroke, cx) {
        return None;
    }
    let context = context.map(|context| {
        gpui::KeyBindingContextPredicate::parse(context)
            .unwrap_or_else(|error| panic!("invalid key context {context}: {error}"))
            .into()
    });
    KeyBinding::load(keystroke, action, context, false, None, cx).ok()
}

/// Every binding of these actions, each as `(keystroke, action, context)`, read from `snapshot`.
fn shell_hotkey_bindings(
    snapshot: &shared_settings::SharedSidebarSettingsSnapshot,
) -> Vec<(String, fn() -> Box<dyn Action>, Option<&'static str>)> {
    let keystroke =
        |key: Option<String>| key.and_then(|key| gpui_keystroke_from_shared_hotkey(&key));
    let mut bindings = Vec::new();
    for (action_id, action) in SHELL_HOTKEY_ACTIONS {
        let normal = keystroke(gpui_normal_hotkey_key_in(snapshot, action_id));
        if let Some(normal) = &normal {
            bindings.push((
                normal.clone(),
                *action,
                Some(gpui_normal_hotkey_context(action_id)),
            ));
        }
        let terminal = keystroke(gpui_terminal_hotkey_key_in(snapshot, action_id));
        if let Some(terminal) = &terminal {
            bindings.push((
                terminal.clone(),
                *action,
                Some(terminal_element::TERMINAL_KEY_CONTEXT),
            ));
        }
        // Ghostty's `shift+insert=paste_from_clipboard`, a fixed second key beside Paste.
        if *action_id == "pasteIntoTerminal" {
            bindings.push((
                "shift-insert".to_string(),
                *action,
                Some(terminal_element::TERMINAL_KEY_CONTEXT),
            ));
        }
        // Zoom In's second key, the `+` the same key types with Shift, in each section where Zoom
        // In is bound.
        if *action_id == "zoomInFocusedView" {
            let plus = if cfg!(target_os = "macos") {
                "cmd-+"
            } else {
                "ctrl-+"
            };
            if normal.is_some() {
                bindings.push((
                    plus.to_string(),
                    *action,
                    Some(gpui_normal_hotkey_context(action_id)),
                ));
            }
            if terminal.is_some() {
                bindings.push((
                    plus.to_string(),
                    *action,
                    Some(terminal_element::TERMINAL_KEY_CONTEXT),
                ));
            }
        }
    }
    bindings
}

/// The bindings for the current settings. Bind them before
/// `gpui_configured_hotkey_key_bindings_from_settings`, so a configured hotkey on the same chord
/// keeps precedence.
pub(crate) fn gpui_shell_hotkey_key_bindings_from_settings(cx: &gpui::App) -> Vec<KeyBinding> {
    shell_hotkey_bindings(&shared_settings::shared_sidebar_settings_snapshot())
        .into_iter()
        .filter_map(|(keystroke, action, context)| key_binding(&keystroke, action(), context, cx))
        .collect()
}

/// Unbind markers for the bindings `snapshot` made, added before a save rebinds them.
///
/// CDXC:Hotkeys 2026-12-24 WHY:
/// Each marker carries its binding's own key context. GPUI ranks a binding without a context as deep as the focused element, above everything the root names, so markers without one kept switching off the Browser's History and Reload and the Annotate key (bound in the root's context) after every settings save, until the app was opened again.
pub(crate) fn gpui_shell_hotkey_unbinds_from_settings(
    snapshot: &shared_settings::SharedSidebarSettingsSnapshot,
    cx: &gpui::App,
) -> Vec<KeyBinding> {
    shell_hotkey_bindings(snapshot)
        .into_iter()
        .filter_map(|(keystroke, action, context)| {
            key_binding(
                &keystroke,
                Box::new(gpui::Unbind(action().name().into())),
                context,
                cx,
            )
        })
        .collect()
}

/// Modifier bits of [`ANNOTATE_PAGE_CHORD`], [`SETTINGS_PAGE_CHORD`] and
/// [`QUESTION_STEP_PAGE_CHORDS`].
pub(crate) const PAGE_CHORD_CONTROL: u32 = 1;
pub(crate) const PAGE_CHORD_ALT: u32 = 2;
pub(crate) const PAGE_CHORD_SHIFT: u32 = 4;
pub(crate) const PAGE_CHORD_COMMAND: u32 = 8;

/// The Annotate hotkey as a Browser page's key handler reads it (Windows virtual key code and
/// the `PAGE_CHORD_*` modifiers), or `None` when it is unbound or not a letter, digit or comma.
/// On Windows and Linux a focused page gets its keys before GPUI's bindings do
/// (`GhostexGpuiSurfaceKeyboardHandler` in cef/shell/lifecycle.rs).
pub(crate) static ANNOTATE_PAGE_CHORD: std::sync::Mutex<Option<(i32, u32)>> =
    std::sync::Mutex::new(None);

/// The Settings hotkey (Ctrl+, by default) as a page's key handler reads it, like
/// [`ANNOTATE_PAGE_CHORD`]: a Ghostex page window or a Browser page that has the keyboard opens
/// Settings with it, as the rest of the app does.
pub(crate) static SETTINGS_PAGE_CHORD: std::sync::Mutex<Option<(i32, u32)>> =
    std::sync::Mutex::new(None);

/// The six question keys (Next, Back, Answer Above and Below, Pick, Note) as a page's key handler
/// reads them, each with its hotkey id: a Live page's window steps its questions with them, and a
/// Browser page passes them to the app, so they work while a page has the keyboard
/// (CDXC:Hotkeys 2026-12-03 DECISION in packages/settings-catalog/src/hotkey_definitions.rs).
pub(crate) static QUESTION_STEP_PAGE_CHORDS: std::sync::Mutex<Vec<(i32, u32, &'static str)>> =
    std::sync::Mutex::new(Vec::new());

/// The hotkey id of the question key `code` and `modifiers` (the `PAGE_CHORD_*` bits) press.
pub(crate) fn question_step_page_chord(code: i32, modifiers: u32) -> Option<&'static str> {
    QUESTION_STEP_PAGE_CHORDS.lock().ok().and_then(|chords| {
        chords
            .iter()
            .find(|(chord_code, chord_modifiers, _)| {
                *chord_code == code && *chord_modifiers == modifiers
            })
            .map(|(_, _, id)| *id)
    })
}

fn page_chord(
    snapshot: &shared_settings::SharedSidebarSettingsSnapshot,
    action_id: &str,
) -> Option<(i32, u32)> {
    let chord = gpui_normal_hotkey_key_in(snapshot, action_id)?;
    let keystroke = gpui_keystroke_from_shared_hotkey(&chord)?;
    let mut parts: Vec<&str> = keystroke.split('-').collect();
    let key = parts.pop()?.to_ascii_uppercase();
    let code = match key.as_bytes() {
        [code] if code.is_ascii_alphanumeric() => *code as i32,
        // VK_OEM_COMMA, the key the Settings hotkey uses.
        [b','] => 0xBC,
        // The question keys' arrows and Enter (VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN).
        b"UP" => 0x26,
        b"DOWN" => 0x28,
        b"LEFT" => 0x25,
        b"RIGHT" => 0x27,
        b"ENTER" => 0x0D,
        // F1 to F24 (VK_F1 is 0x70), which a macropad can send.
        [b'F', digits @ ..] if !digits.is_empty() => {
            match std::str::from_utf8(digits).ok()?.parse::<i32>().ok()? {
                number @ 1..=24 => 0x6F + number,
                _ => return None,
            }
        }
        _ => return None,
    };
    let mut modifiers = 0;
    for part in parts {
        modifiers |= match part {
            "ctrl" | "control" => PAGE_CHORD_CONTROL,
            "alt" | "option" => PAGE_CHORD_ALT,
            "shift" => PAGE_CHORD_SHIFT,
            "cmd" | "super" | "win" | "platform" => PAGE_CHORD_COMMAND,
            _ => return None,
        };
    }
    Some((code, modifiers))
}

/// The shell bindings and then the configured hotkeys for the current settings, in that order.
pub(crate) fn gpui_bind_hotkeys_from_settings(cx: &mut gpui::App) {
    let snapshot = shared_settings::shared_sidebar_settings_snapshot();
    if let Ok(mut chord) = ANNOTATE_PAGE_CHORD.lock() {
        *chord = page_chord(&snapshot, "toggleAnnotate");
    }
    if let Ok(mut chord) = SETTINGS_PAGE_CHORD.lock() {
        *chord = page_chord(&snapshot, "openSettings");
    }
    if let Ok(mut chords) = QUESTION_STEP_PAGE_CHORDS.lock() {
        *chords = [
            "nextWaitingQuestion",
            "previousWaitingQuestion",
            "questionAnswerUp",
            "questionAnswerDown",
            "questionPick",
            "questionNote",
        ]
        .into_iter()
        .filter_map(|id| page_chord(&snapshot, id).map(|(code, modifiers)| (code, modifiers, id)))
        .collect();
    }
    let shell_hotkeys = gpui_shell_hotkey_key_bindings_from_settings(cx);
    cx.bind_keys(shell_hotkeys);
    let configured_hotkeys = gpui_configured_hotkey_key_bindings_from_settings(cx);
    cx.bind_keys(configured_hotkeys);
}
