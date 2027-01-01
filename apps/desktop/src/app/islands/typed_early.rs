//! What is typed or pasted into a terminal while it wakes up. It belongs to that terminal, also when
//! the user goes elsewhere meanwhile, and is typed into it as soon as it is attached.
//!
//! CDXC:Islands 2027-01-01 WHY:
//! A sleeping terminal takes a while to wake, longest on Windows, and what was typed right after opening it was lost. It may be a password, so it stays in memory only: no log, no `Debug`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ghostex_islands_core::ContentId;
use gpui::{Context, Entity, KeyDownEvent, Window};

use super::chats::{content_id, shell_id};
use crate::app::core::*;
use crate::app::model::TerminalSessionId;
use crate::app::model::focus_and_keyboard::*;
use crate::terminal_element::{TerminalView, may_be_typed_later};

/// Later nobody expects an Enter from back then any more.
const GOOD_FOR: Duration = Duration::from_secs(120);

enum Input {
    Key {
        event: KeyDownEvent,
        caps_lock: bool,
    },
    /// Its text is there once the clipboard was read.
    Paste { number: u64, text: Option<String> },
}

#[derive(Default)]
pub(super) struct TypedEarly {
    inputs: VecDeque<Input>,
    since: Option<Instant>,
    pastes: u64,
    /// The user is asked about a paste, and the rest waits for the answer.
    asks: bool,
}

impl TypedEarly {
    fn push(&mut self, input: Input) {
        // That was about the terminal before this one.
        if self.asks {
            self.clear();
        }
        if self.inputs.is_empty() {
            self.since = Some(Instant::now());
        }
        self.inputs.push_back(input);
    }

    fn too_old(&self) -> bool {
        !self.inputs.is_empty() && self.since.is_some_and(|since| since.elapsed() > GOOD_FOR)
    }

    /// Forgets everything. Whether there was something.
    fn clear(&mut self) -> bool {
        self.asks = false;
        let had = !self.inputs.is_empty();
        self.inputs.clear();
        had
    }
}

impl GhostexGpuiApp {
    /// The terminal in front while it is not attached yet.
    pub(crate) fn waking_island_terminal(&self) -> Option<TerminalSessionId> {
        let waking = self.islands_on()
            && matches!(
                self.shell_keyboard_owner(),
                ShellKeyboardOwner::TerminalMounting
            );
        self.focused_island_terminal().filter(|_| waking)
    }

    /// Keeps a key for the terminal in front that still wakes up. Whether it did.
    pub(super) fn waking_terminal_keeps_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let Some(shell) = self.waking_island_terminal() else {
            return false;
        };
        if !may_be_typed_later(event)
            || self.main_window_text_field_owns_focus(window, cx)
            || self.native_sidebar_stop_focused(window)
            || self.in_window_popup_has_keyboard(window, cx)
        {
            return false;
        }
        let Some(terminal) = self.island_terminal_mut(shell) else {
            return false;
        };
        terminal.typed_early.push(Input::Key {
            event: event.clone(),
            caps_lock: window.capslock().on,
        });
        true
    }

    /// A paste for the terminal in front that still wakes up has its place among the keys now.
    /// `early_paste_was_read` brings its text.
    pub(crate) fn keep_place_for_early_paste(&mut self) -> Option<(TerminalSessionId, u64)> {
        let shell = self.waking_island_terminal()?;
        let early = &mut self.island_terminal_mut(shell)?.typed_early;
        early.pastes += 1;
        let number = early.pastes;
        early.push(Input::Paste { number, text: None });
        Some((shell, number))
    }

    pub(crate) fn early_paste_was_read(
        &mut self,
        (shell, number): (TerminalSessionId, u64),
        read: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.island_terminal_mut(shell) else {
            return;
        };
        let inputs = &mut terminal.typed_early.inputs;
        let is_it =
            |input: &Input| matches!(input, Input::Paste { number: its, .. } if *its == number);
        let Some(at) = inputs.iter().position(is_it) else {
            return;
        };
        match read {
            Some(read) => {
                inputs[at] = Input::Paste {
                    number,
                    text: Some(read),
                };
            }
            None => {
                inputs.remove(at);
            }
        }
        if let Some(id) = content_id(shell) {
            self.type_what_came_early(id, cx);
        }
    }

    /// Types what waited for the terminal, which is attached now, in the order it came.
    pub(super) fn type_what_came_early(&mut self, id: ContentId, cx: &mut Context<Self>) {
        loop {
            let Some(terminal) = self.islands.terminals.get_mut(&id) else {
                return;
            };
            let Some(view) = terminal.record().map(|record| record.view.clone()) else {
                return;
            };
            let early = &mut terminal.typed_early;
            if early.asks {
                return;
            }
            if early.too_old() {
                self.lose_what_came_early(id, cx);
                return;
            }
            match early.inputs.front() {
                None | Some(Input::Paste { text: None, .. }) => return,
                Some(_) => {}
            }
            match early.inputs.pop_front() {
                Some(Input::Key { event, caps_lock }) => {
                    view.update(cx, |view, cx| view.type_key(&event, caps_lock, cx));
                }
                Some(Input::Paste {
                    text: Some(text), ..
                }) => {
                    // Also with paste protection off: the program has not said yet that it takes a
                    // paste as a whole, so each line break would be an Enter.
                    let asks = view.update(cx, |view, _| view.paste_requires_confirmation(&text));
                    let goes_on = if asks {
                        let asked = self.ask_before_terminal_paste(text, view, cx);
                        if asked && let Some(terminal) = self.islands.terminals.get_mut(&id) {
                            terminal.typed_early.asks = true;
                        }
                        asked
                    } else {
                        text.is_empty() || view.update(cx, |view, cx| view.paste_text(&text, cx))
                    };
                    if !goes_on {
                        if let Some(terminal) = self.islands.terminals.get_mut(&id) {
                            terminal.typed_early.clear();
                        }
                        self.say_typing_was_lost(id, cx);
                        return;
                    }
                }
                Some(Input::Paste { text: None, .. }) | None => return,
            }
        }
    }

    /// The user answered whether a paste may go into `view`. What was typed after it follows only
    /// then: without the paste it would be another command.
    pub(crate) fn early_paste_was_answered(
        &mut self,
        view: &Entity<TerminalView>,
        pasted: bool,
        cx: &mut Context<Self>,
    ) {
        let mut terminals = self.islands.terminals.iter_mut();
        let asked = terminals.find(|(_, terminal)| {
            terminal.typed_early.asks
                && terminal.record().is_some_and(|record| record.view == *view)
        });
        let Some((id, terminal)) = asked else {
            return;
        };
        let id = *id;
        terminal.typed_early.asks = false;
        if pasted {
            self.type_what_came_early(id, cx);
        } else {
            self.lose_what_came_early(id, cx);
        }
    }

    /// The terminal can't get what was typed for it any more: the user hears of it.
    pub(super) fn lose_what_came_early(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let terminal = self.islands.terminals.get_mut(&id);
        if !terminal.is_some_and(|terminal| terminal.typed_early.clear()) {
            return;
        }
        self.say_typing_was_lost(id, cx);
    }

    fn say_typing_was_lost(&mut self, id: ContentId, cx: &mut Context<Self>) {
        let title = self
            .island_title_for_shell_session(shell_id(id))
            .unwrap_or_else(|| "The terminal".to_string());
        self.dispatch_gpui_workspace_action_toast(
            "warning",
            "Typing not sent",
            &format!("{title} did not get what you typed while it was waking up. Type it again."),
            cx,
        );
    }
}
