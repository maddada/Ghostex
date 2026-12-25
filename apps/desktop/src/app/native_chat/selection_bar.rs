//! The bar that floats by a transcript selection: Copy, Add to Chat and Reply, the rows the
//! transcript's right-click menu shows for a selection (`transcript_menu.rs`), drawn the way an
//! inline command's hover bar is (`run_command.rs`).
//!
//! CDXC:SessionChat 2026-11-13 DECISION:
//! User: "Add the ability to reply or add to chat any part of the text by just selecting it in the chat transcript. We need to show buttons just like the ones we show when we hover over a command." A drag, double or triple click that leaves text selected in the main transcript (replies, the user's own messages, tool output, code) shows the bar by the point the press was released. Its buttons are the core's selection rows (`transcript_menu_rows` in packages/gx-chat-core/src/composer/transcript_menu.rs), so they run exactly what the menu's rows run and are left out when the menu disables them. It goes when the selection is cleared (any press outside it), the transcript scrolls, or on Escape; it never takes Cmd+C or the drag itself.
//!
//! Save as Boost shows only for words selected inside one of the user's own prompts, never the
//! agent's (CDXC:Boosts 2026-12-03 in the core's `transcript_menu.rs`): `own_prompt_row` notes a
//! press and release on a prompt, and the release is read once the event has gone out.
//!
//! CDXC:SessionChat 2026-11-13 WHY:
//! CDXC:Boosts 2026-11-20 DECISION:
//! User: "selecting text in the chat box doesn't show 'Save as Boost' until right-click ... Make
//! Save as Boost appear for a chat-box selection the same way as for transcript selections". A
//! drag, double or triple click that leaves words selected in the chat box shows the same bar
//! above the release point with one labelled button, Save as Boost (only while Boosts are on); it
//! goes when the selection collapses (typing, a click, an arrow key) or on Escape.
//!
//! CDXC:SessionChat 2026-11-13 WHY:
//! It is drawn in the chat's own window, like the command bar, and not as a frosted child window: a press on it then clears the window's selection as any press does (the selection layer clears on capture), so the bar keeps the text it was shown for and acts on that, and stays up until the release, unless the press began outside it.

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, Context, Focusable as _, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    ScrollEvent, StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas, deferred,
    div, point, px, svg,
};
use serde_json::{Value, json};

/// The open bar, one per chat.
#[derive(Default)]
pub(in crate::app::native_chat) struct SelectionBarState {
    /// What the bar acts on and where it sits, while it is up.
    open: Option<OpenBar>,
    /// The left press now held began in the main transcript, so its release may leave a selection.
    press_in_transcript: bool,
    /// The left press now held began in the chat box, so its release may leave words selected there.
    press_in_composer: bool,
    /// The left press now held began on the bar: the selection it cleared keeps the bar up until
    /// the release, which may be the bar's own click.
    press_on_bar: bool,
    /// Where the last left press and release in the window were, to match them with the prompt
    /// they landed on (`prompt_press`, `prompt_release`).
    press_at: Option<Point<Pixels>>,
    release_at: Option<Point<Pixels>>,
    /// The user's own prompt the last left press and release landed on, with where they were:
    /// the prompt's listeners and the window's run in no set order, so the place ties them to the
    /// same press.
    prompt_press: Option<(String, Point<Pixels>)>,
    prompt_release: Option<(String, Point<Pixels>)>,
    /// The message the last left press and release landed on, with where they were, as for
    /// `prompt_press`: a selection made inside one message maps back to its real text there
    /// (`real_selection_in`).
    message_press: Option<(std::sync::Arc<Value>, Point<Pixels>)>,
    message_release: Option<(std::sync::Arc<Value>, Point<Pixels>)>,
    /// The selected words, trimmed, when the press and release that made them were both in the same
    /// prompt of the user's own: only those offer Save as Boost (CDXC:Boosts 2026-12-03 in the
    /// core's `transcript_menu.rs`).
    own_prompt_selection: Option<String>,
    /// The Reply row's command for the transcript selection the last release left, with the
    /// trimmed text it quotes (Type to reply, `type_to_reply`).
    reply: Option<(String, Value)>,
    /// The Reply card was opened by typing: keys that reach the chat before the card takes them go
    /// into it, until the next press.
    typing_reply: bool,
    /// Where the bar was last drawn, which is where a typed Reply opens, as a clicked one does.
    shown_at: Option<Point<Pixels>>,
}

struct OpenBar {
    /// The core's selection rows (Copy, Add to Chat, Reply) for the selected text.
    rows: Vec<Value>,
    /// The release point, in window coordinates.
    at: Point<Pixels>,
    /// The selection is the chat box's (Save as Boost), not the transcript's.
    composer: bool,
}

impl NativeChatView {
    /// The window-wide listeners that open and close the bar. A selection drag usually ends outside
    /// the transcript's text views, and the selection layer takes the release in the capture phase
    /// for the same reason, so these listen on the window rather than on the transcript's element.
    pub(super) fn selection_bar_listeners(&self, cx: &mut Context<Self>) -> AnyElement {
        let chat = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let down = chat.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if !phase.capture() || event.button != MouseButton::Left {
                        return;
                    }
                    let _ = down.update(cx, |chat, _| {
                        chat.selection_bar.press_at = Some(event.position);
                        chat.selection_bar.reply = None;
                        chat.selection_bar.typing_reply = false;
                        chat.selection_bar.press_in_transcript =
                            chat.in_main_transcript(event.position);
                        chat.selection_bar.press_in_composer =
                            chat.composer_bounds.get().contains(&event.position);
                    });
                });
                let up = chat.clone();
                // Registered after the selection layer's own release listener (it is the root's
                // first child), so the selection this release leaves is final when this runs.
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if !phase.capture() || event.button != MouseButton::Left {
                        return;
                    }
                    let _ = up.update(cx, |chat, cx| {
                        chat.selection_bar.release_at = Some(event.position);
                        // After the whole release has gone out: a prompt's own listener
                        // (`own_prompt_row`) may run after this one.
                        let at = event.position;
                        cx.defer_in(window, move |chat, window, cx| {
                            chat.selection_bar_release(at, window, cx)
                        });
                    });
                });
                let scroll = chat.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if !phase.capture() {
                        return;
                    }
                    let _ = scroll.update(cx, |chat, cx| {
                        if chat.selection_bar.open.is_some()
                            && chat.in_main_transcript(event.position)
                        {
                            chat.close_selection_bar(cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// A left release: shows the bar for the selection a press in the transcript left, and
    /// drops a bar whose press began on it and ended elsewhere.
    fn selection_bar_release(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from_transcript = std::mem::take(&mut self.selection_bar.press_in_transcript);
        let from_composer = std::mem::take(&mut self.selection_bar.press_in_composer);
        if std::mem::take(&mut self.selection_bar.press_on_bar) {
            // The bar's click, if the release is on it, runs after this and closes it; a render
            // without a selection closes it otherwise.
            cx.notify();
            return;
        }
        if from_composer && !from_transcript {
            if let Some(text) = self.composer_selection_for_boost(cx) {
                let rows = vec![json!({
                    "label": "Save as Boost",
                    "iconPath": "titlebar/sparkles.svg",
                    "command": {"type": "saveAsBoost", "text": text},
                })];
                self.selection_bar.open = Some(OpenBar {
                    rows,
                    at,
                    composer: true,
                });
                cx.notify();
            }
            return;
        }
        if !from_transcript || self.snapshot["subagent"].is_object() {
            return;
        }
        let selected = gpui_component::TextSelection::selected_text(window, cx);
        let selection = selected.trim().to_owned();
        let scope = self.selection_scope();
        let bar = &mut self.selection_bar;
        // What the bar's rows put in the chat box or copy (Reply, Add to Chat, Copy, Save as Boost)
        // is the real text behind a masked selection, mapped inside that one message
        // (Broadcast mode masks only what is drawn); a selection it cannot map stays as drawn.
        let real_of = |selected: &str| match scope.as_deref() {
            Some(scope) => crate::app::screenshot_mode::real_selection_in(scope, selected),
            None => selected.to_string(),
        };
        let real_selection = real_of(&selection);
        let in_prompt = match (&bar.prompt_press, &bar.prompt_release) {
            (Some((pressed, press_at)), Some((released, release_at))) => {
                pressed == released
                    && Some(*press_at) == bar.press_at
                    && Some(*release_at) == bar.release_at
            }
            _ => false,
        };
        // As drawn: Save as Boost is offered by comparing it with the selection as drawn.
        bar.own_prompt_selection = (in_prompt && !selection.is_empty()).then(|| selection.clone());
        if selection.is_empty() {
            return;
        }
        // Copy on select (`chatCopyOnSelect`): the chat's twin of the terminal's
        // `terminalCopyOnSelect`, for transcript selections only, never the chat box. It copies
        // the untrimmed text so a code line keeps its indentation.
        if crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("chatCopyOnSelect")
            .and_then(Value::as_bool)
            == Some(true)
        {
            crate::app::helpers::gpui_copy_to_clipboard(
                gpui::ClipboardItem::new_string(real_of(&selected)),
                cx,
            );
        }
        // The composer hides behind a question card, which is when Add to Chat and Reply are off.
        let question_active = self.snapshot["questionCard"]["visible"] == true
            && self.snapshot["prompt"]["kind"] == "question";
        let rows = ghostex_gx_chat_core::composer::transcript_menu::transcript_menu_rows(
            None,
            &real_selection,
            question_active,
            self.snapshot["quotePills"] == true,
            self.selection_is_agent_text(&selection),
        );
        let rows: Vec<Value> = serde_json::to_value(rows)
            .ok()
            .and_then(|rows| rows.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|row| row["disabled"] != true)
            .collect();
        self.selection_bar.reply = rows
            .iter()
            .find(|row| row["command"]["type"] == "replyToSelection")
            // Type to reply compares the selection as drawn; the command quotes the real text.
            .map(|row| (selection.clone(), row["command"].clone()));
        if rows.is_empty() {
            return;
        }
        self.selection_bar.open = Some(OpenBar {
            rows,
            at,
            composer: false,
        });
        cx.notify();
    }

    /// Whether `selection` is anything but words selected inside one prompt of the user's own: an
    /// agent's reply, tool output, code, a card, or a selection that spans several rows.
    pub(super) fn selection_is_agent_text(&self, selection: &str) -> bool {
        self.selection_bar.own_prompt_selection.as_deref() != Some(selection)
    }

    /// The selection now in the window, trimmed, with the real text behind it when the last press
    /// and release were inside one message and it maps there exactly; as drawn otherwise.
    pub(super) fn transcript_selection(
        &self,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (String, String) {
        let selection = gpui_component::TextSelection::selected_text(window, cx)
            .trim()
            .to_owned();
        let real = match self.selection_scope() {
            Some(scope) => crate::app::screenshot_mode::real_selection_in(&scope, &selection),
            None => selection.clone(),
        };
        (selection, real)
    }

    /// The message (or opened row, `detail_scope_row`) the last left press and release were both
    /// in, when they were: the selection they made is mapped inside it alone (the main transcript
    /// and the subagent viewer).
    fn selection_scope(&self) -> Option<std::sync::Arc<Value>> {
        let bar = &self.selection_bar;
        match (&bar.message_press, &bar.message_release) {
            (Some((pressed, press_at)), Some((released, release_at)))
                if pressed["id"] == released["id"]
                    && Some(*press_at) == bar.press_at
                    && Some(*release_at) == bar.release_at =>
            {
                Some(released.clone())
            }
            _ => None,
        }
    }

    /// An opened row's output or diff (`rowDetails[key]`), drawn inside its message but shipped
    /// apart: a selection made inside it maps inside that detail alone. Its listeners run after
    /// the message's (capture runs outside in), so the innermost scope is the one kept.
    pub(super) fn detail_scope_row(
        &self,
        key: &str,
        row: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scope = std::sync::Arc::new(serde_json::json!({
            "id": format!("detail:{key}"),
            "detail": &self.row_details[key],
        }));
        self.selection_scope_row(&scope, row, cx)
    }

    /// Cmd+C and Edit → Copy on a transcript selection while Broadcast mode masks it: the real text
    /// behind it, when it maps inside the one message it was made in. `false` when there is
    /// nothing to change, and the selection is copied as drawn by the text view.
    ///
    /// CDXC:ScreenshotMode 2026-12-17 WHY: the text view and the window root copy the drawn
    /// selection themselves (gpui-component `text_view.rs`, `root.rs`), past the app's copy helper,
    /// so the chat answers the copy first in its capture pass (`composer_copy`).
    pub(super) fn copy_real_transcript_selection(
        &self,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> bool {
        if !crate::app::screenshot_mode::screenshot_mode_on() {
            return false;
        }
        let (selection, real) = self.transcript_selection(window, cx);
        if selection.is_empty() || real == selection {
            return false;
        }
        crate::app::helpers::gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(real), cx);
        true
    }

    /// Any message row, with listeners that note a left press or release on it, so a selection
    /// made inside one message maps back to its real text (`message_press`).
    pub(super) fn selection_scope_row(
        &self,
        message: &std::sync::Arc<Value>,
        row: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pressed = message.clone();
        let released = message.clone();
        div()
            .w_full()
            .min_w_0()
            .capture_any_mouse_down(cx.listener(move |chat, event: &MouseDownEvent, _, _| {
                if event.button == MouseButton::Left {
                    chat.selection_bar.message_press = Some((pressed.clone(), event.position));
                }
            }))
            .capture_any_mouse_up(cx.listener(move |chat, event: &MouseUpEvent, _, _| {
                if event.button == MouseButton::Left {
                    chat.selection_bar.message_release = Some((released.clone(), event.position));
                }
            }))
            .child(row)
            .into_any_element()
    }

    /// A prompt of the user's own (`id`), with listeners that note a left press or release on it,
    /// so a selection made inside it keeps Save as Boost.
    pub(super) fn own_prompt_row(
        &self,
        id: String,
        row: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let release_id = id.clone();
        div()
            .w_full()
            .min_w_0()
            .capture_any_mouse_down(cx.listener(move |chat, event: &MouseDownEvent, _, _| {
                if event.button == MouseButton::Left {
                    chat.selection_bar.prompt_press = Some((id.clone(), event.position));
                }
            }))
            .capture_any_mouse_up(cx.listener(move |chat, event: &MouseUpEvent, _, _| {
                if event.button == MouseButton::Left {
                    chat.selection_bar.prompt_release = Some((release_id.clone(), event.position));
                }
            }))
            .child(row)
            .into_any_element()
    }

    pub(super) fn close_selection_bar(&mut self, cx: &mut Context<Self>) {
        if self.selection_bar.open.take().is_some() {
            cx.notify();
        }
    }

    /// Type to reply (`chatTypeToReply`, on by default): with text selected in the transcript, a
    /// typed character opens the selection's Reply card holding it, as clicking Reply and typing
    /// would. Answers whether it took the key.
    ///
    /// CDXC:SessionChat 2026-12-06 DECISION:
    /// User: "Just select text in chat transcript then start typing to show the reply box and be able to type in it (should be enabled by default but can be disabled in chat settings". Only a character opens it (never a chord with Cmd or Ctrl, Space, Enter or an arrow), only while the selection the bar was shown for is still there and its Reply is allowed, and never while another of the chat's fields (the find bar, a note, an answer) has the keys. The card's window takes a moment to come up, so what is typed until it has the keys goes into it too.
    pub(super) fn type_to_reply(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        if modifiers.platform || modifiers.control || modifiers.function {
            return false;
        }
        let Some(text) = key.key_char.as_deref() else {
            return false;
        };
        if text.is_empty() || text.chars().any(char::is_control) {
            return false;
        }
        if self.selection_bar.typing_reply {
            if self.reply_popover.opening {
                let draft = format!("{}{text}", self.kept_session_reply());
                self.keep_session_reply(&draft, cx);
                return true;
            }
            if let Some(input) = self
                .reply_popover
                .input
                .as_ref()
                .and_then(|input| input.upgrade())
                .filter(|_| self.reply_popover.handle.is_some())
            {
                let value = format!("{}{text}", input.read(cx).value());
                let caret = value.encode_utf16().count();
                self.set_reply_text(&input, value, caret, cx);
                return true;
            }
            // The card was closed: a key now opens a new one, as the first did.
            self.selection_bar.typing_reply = false;
        }
        if event.is_held
            || text.trim().is_empty()
            || crate::shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .get("chatTypeToReply")
                .and_then(Value::as_bool)
                == Some(false)
            || self.snapshot["subagent"].is_object()
            || self.other_chat_text_field_focused(window, cx)
        {
            return false;
        }
        let Some((selection, mut command)) = self.selection_bar.reply.clone() else {
            return false;
        };
        if gpui_component::TextSelection::selected_text(window, cx).trim() != selection.as_str() {
            self.selection_bar.reply = None;
            return false;
        }
        let at = self
            .selection_bar
            .shown_at
            .filter(|_| self.selection_bar.open.is_some())
            .or(self.selection_bar.release_at)
            .unwrap_or_default();
        command["at"] = json!([f32::from(at.x), f32::from(at.y)]);
        command["typedFirst"] = json!(text);
        self.selection_bar.open = None;
        self.selection_bar.typing_reply = true;
        self.open_reply_popover(&command, window, cx);
        cx.notify();
        true
    }

    /// A Reply box opens while a secret request waits: the private field gives up the keyboard, and
    /// what is typed before the box's window has it goes into the box (`type_to_reply`). True when
    /// it did. A chat box being typed in keeps its keyboard.
    ///
    /// CDXC:Secrets 2026-12-25 WHY:
    /// The box is a window of its own, so on a busy computer (or a desktop that never hands it the
    /// keyboard) the first words of a reply went into the private field behind it, and Enter saved
    /// them as the secret.
    pub(super) fn keep_typing_off_the_secret(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let own_window = self.input_window == Some(window.window_handle().window_id());
        let composing = self
            .input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if !own_window || composing || !self.secret_request_open() {
            return false;
        }
        self.selection_bar.typing_reply = true;
        self.surface_focus.clone().focus(window, cx);
        true
    }

    /// Whether typing belongs to an open Reply box though this window still has the keyboard, and
    /// never to the private field of a waiting secret request.
    pub(super) fn reply_box_takes_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.selection_bar.typing_reply
            && (self.reply_popover.opening || self.reply_popover.handle.is_some())
            && self.secret_request_open()
            && !self.chat_text_field_focused(window, cx)
    }

    /// Escape closes the bar and goes on to whatever else it does in the chat.
    pub(super) fn selection_bar_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.close_selection_bar(cx);
        }
    }

    /// The bar, below the release point (above it when the transcript has no room there), or
    /// nothing. A selection cleared some other way (Cmd+A in the chat box, a pane change) closes it
    /// at the chat's next draw.
    pub(super) fn render_selection_bar(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.selection_bar.open.as_ref()?;
        let composer = open.composer;
        let selected = if composer {
            self.composer_selection_for_boost(cx).is_some()
        } else {
            gpui_component::TextSelection::has_selection(window, cx)
        };
        if !self.selection_bar.press_on_bar && !selected {
            self.selection_bar.open = None;
            return None;
        }
        let s = p.scale;
        let look = super::run_command::hover_bar_look(p);
        let height = look.button_size + (look.padding + look.border_width) * 2.0;
        // Clear of the line the release was on: half a line, then the bar's spacing.
        let clearance = px(12.0 * s) + look.spacing;
        let viewport = self.list.viewport_bounds();
        let at = point(
            open.at.x.clamp(viewport.left(), viewport.right()),
            open.at.y.clamp(viewport.top(), viewport.bottom()),
        );
        // The chat box's bar goes above the release, over the transcript, never below the box.
        let at = if composer { open.at } else { at };
        let below = !composer && at.y + clearance + height <= viewport.bottom();
        let position = if below {
            point(at.x, at.y + clearance)
        } else {
            point(at.x, at.y - clearance)
        };
        self.selection_bar.shown_at = Some(position);
        let open = self.selection_bar.open.as_ref()?;
        let buttons = open
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let label =
                    gpui::SharedString::from(row["label"].as_str().unwrap_or_default().to_owned());
                let tooltip = label.clone();
                let icon = gpui::SharedString::from(
                    row["iconPath"].as_str().unwrap_or_default().to_owned(),
                );
                let mut command = row["command"].clone();
                if command["type"] == "replyToSelection" {
                    // The Reply popover opens where the bar is, as it opens where the menu was.
                    command["at"] = json!([f32::from(position.x), f32::from(position.y)]);
                }
                div()
                    .id(("chat-selection-bar-action", index))
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(look.button_size)
                    .map(|button| {
                        if composer {
                            // One button alone reads as a word, not a bare icon.
                            button.gap(px(5.0 * s)).px(px(7.0 * s))
                        } else {
                            button.w(look.button_size)
                        }
                    })
                    .rounded(look.button_radius)
                    .chat_cursor_pointer()
                    .hover(move |style| style.bg(look.button_hover_background))
                    // The chat box's button names itself; the icon-only ones say it on hover.
                    .when(!composer, |button| {
                        button.tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                        })
                    })
                    .child(
                        svg()
                            .path(icon)
                            .size(look.icon_size)
                            .text_color(look.icon_color)
                            .flex_shrink_0(),
                    )
                    .when(composer, |button| {
                        button.child(
                            div()
                                .text_size(px(12.0 * s))
                                .text_color(look.icon_color)
                                .whitespace_nowrap()
                                .child(label.clone()),
                        )
                    })
                    .on_click(cx.listener(move |chat, _, window, cx| {
                        cx.stop_propagation();
                        chat.selection_bar.open = None;
                        chat.handle_action(
                            &super::actions::NativeChatAction {
                                command: command.clone(),
                            },
                            window,
                            cx,
                        );
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let bar = div()
            .id("chat-selection-bar")
            .role(gpui::Role::Toolbar)
            .aria_label("Selection")
            .flex()
            .items_center()
            .gap(look.gap)
            .p(look.padding)
            .rounded(look.radius)
            .border(look.border_width)
            .border_color(look.border_color)
            .bg(look.background)
            .shadow(look.shadow.clone())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|chat, _, _, cx| {
                    chat.selection_bar.press_on_bar = true;
                    // The press is the bar's: it starts no new selection in the text under it.
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down_out(cx.listener(|chat, _, _, cx| chat.close_selection_bar(cx)))
            .children(buttons);
        Some(
            deferred(
                anchored()
                    .position(position)
                    .anchor(if below {
                        Anchor::TopLeft
                    } else {
                        Anchor::BottomLeft
                    })
                    .snap_to_window_with_margin(px(8.0 * s))
                    .child(bar),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
