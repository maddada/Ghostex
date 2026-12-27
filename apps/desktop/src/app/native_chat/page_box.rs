//! The chat box as a Live page's "Ask for changes" box: a chat view that draws nothing but its
//! chat box, takes its keys and hands its finished text to the app
//! (packages/gx-chat-core/src/composer/page_box.rs has what it is and why). Who shows it, closes
//! the page and sends the request is app/page_change_box.rs.
//!
//! CDXC:LivePages 2026-12-24 WHY:
//! Enter writes a new line and Cmd+Enter (Ctrl+Enter) sends here whatever the chat's own Enter setting is, because the page's box this one takes the place of always did, and Escape closes the list, then the box, and never the page.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, EntityInputHandler as _, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use serde_json::{Value, json};

use super::appearance::ChatAppearance;
use super::cursor::ChatCursor as _;
use super::keyboard::ComposerInputActions as _;
use super::state::{NativeChatEvent, NativeChatView};

/// The longest request gxserver takes (`CHANGE_NOTE_MAX_CHARS`, server/src/visual_pages/user_actions.rs).
const MAX_CHARS: usize = 16_000;

/// Held in `send_after_suggestion_pick`: Enter was pressed while a pick was on its way.
const NEW_LINE: &str = "newLine";

/// What a page box tells whoever shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PageBoxEvent {
    /// Send was pressed. The page can close now; the text follows as `Ready`, once the files on
    /// their way are in.
    Sent,
    Ready {
        text: String,
        change_id: String,
    },
    /// A file could not be attached after Send: the words are back in the box's own draft.
    Failed,
    /// Escape or the x.
    Cancelled,
}

impl NativeChatView {
    pub(crate) fn is_page_box(&self) -> bool {
        self.config.page_box.is_some()
    }

    fn page_box_event(&self, event: PageBoxEvent, cx: &mut Context<Self>) {
        cx.emit(NativeChatEvent::PageBox(event));
    }

    /// The host actions of the core that are a page box's own; whether `request` was one.
    pub(super) fn take_page_box_request(
        &mut self,
        request: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        if request["method"] != ghostex_gx_chat_core::composer::page_box::HANDED_OVER {
            return false;
        }
        let text = |key: &str| {
            request["params"][key]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        self.page_box_event(
            PageBoxEvent::Ready {
                text: text("text"),
                change_id: text("changeId"),
            },
            cx,
        );
        true
    }

    /// Send. The page closes on the press, so whatever the text still waits for (the chat box
    /// starting, a clipboard being read, a file on its way) is waited for afterwards
    /// (`page_box_resume`).
    pub(super) fn submit_page_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.page_box_sent {
            if self.draft.trim().is_empty()
                && !self.attachments_on_their_way()
                && !self.paste_reading()
            {
                return;
            }
            if self.draft.chars().count() > MAX_CHARS {
                cx.emit(NativeChatEvent::Host(json!({
                    "type": "toast",
                    "level": "warning",
                    "title": "Request too long",
                    "description": "Shorten it, or attach the long part as a file.",
                })));
                return;
            }
            self.retry_failed_uploads(cx);
            if self.refuse_send_for_lost_stand_ins(cx) || self.hold_secret_like_send(cx) {
                return;
            }
            self.cancel_dictation(cx);
            self.page_box_sent = true;
            self.page_box_event(PageBoxEvent::Sent, cx);
        }
        if !self.composer_ready {
            self.held_send = Some("send".to_owned());
            return;
        }
        if self.hold_send_for_attachments("send", cx) || self.hold_send_for_carry("send", cx) {
            return;
        }
        let (Ok(next_id), Ok(change_id)) = (
            crate::app::helpers::gpui_random_uuid_string(),
            crate::app::helpers::gpui_random_uuid_string(),
        ) else {
            self.page_box_event(PageBoxEvent::Failed, cx);
            return;
        };
        let mut submission = json!({"type":"send","text":self.draft,"interrupt":false,
            "sendRequestId":change_id,
            "draftVersion":{"draftId":self.draft_id,"revision":self.draft_revision.max(1)}});
        self.claim_uploads_for_send(&mut submission, cx);
        self.pending_send = true;
        self.draft.clear();
        self.draft_id = next_id;
        self.draft_revision = 1;
        self.failed_upload_undo.clear();
        if let Some(input) = &self.input {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.invoke(submission, cx);
    }

    /// Puts the words of a request that was not sent back in the box, unless it has words already.
    pub(crate) fn page_box_restore(&mut self, words: &str, cx: &mut Context<Self>) {
        if words.is_empty() {
            return;
        }
        if !self.composer_ready {
            self.page_box_words = Some(words.to_owned());
        } else if self.draft.trim().is_empty() {
            self.replace_draft(words, false, false, cx);
        }
    }

    /// The text a pick left, with the new line that Enter asked for before the pick was in.
    pub(super) fn page_box_line_after_pick(
        &mut self,
        content: &str,
        caret_utf16: Option<usize>,
    ) -> (String, Option<usize>) {
        let mut content = content.to_owned();
        if self.send_after_suggestion_pick != Some(NEW_LINE) {
            return (content, caret_utf16);
        }
        self.send_after_suggestion_pick = None;
        let caret = caret_utf16.unwrap_or_else(|| content.encode_utf16().count());
        let mut units = 0;
        let at = content
            .char_indices()
            .find(|(_, character)| {
                let here = units >= caret;
                units += character.len_utf16();
                here
            })
            .map_or(content.len(), |(at, _)| at);
        content.insert(at, '\n');
        (content, Some(caret + 1))
    }

    /// Goes on with a sent request after its page closed: nothing draws this view any more, and
    /// drawing is what lets a held send go (`release_held_send`).
    pub(crate) fn page_box_resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_held_send(window, cx);
    }

    pub(super) fn page_box_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page_box_takes_key(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    fn page_box_takes_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let bare = !key.modifiers.alt && !key.modifiers.control && !key.modifiers.platform;
        let escape = key.key == "escape" && bare && !key.modifiers.shift;
        if escape && self.image_viewer.request.is_some() {
            self.close_image_viewer(cx);
            return true;
        }
        if self.input.is_none() || self.input_needs_sync {
            self.ensure_input(window, cx);
        }
        let Some(input) = self.input.clone() else {
            return false;
        };
        if input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }) {
            return false;
        }
        let send = key.key == "enter"
            && (key.modifiers.platform || key.modifiers.control)
            && !key.modifiers.shift
            && !key.modifiers.alt;
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        if !focused || !self.composer_painted_focused() {
            if escape {
                self.page_box_event(PageBoxEvent::Cancelled, cx);
                return true;
            }
            if send {
                if !event.is_held {
                    self.submit_page_box(window, cx);
                }
                return true;
            }
            if key.key == "enter" || key.key == "tab" {
                return false;
            }
            return self.composer_background_key(key, window, cx);
        }
        if let Some(command) = super::edit_shortcuts::composer_terminal_chord(key) {
            self.composer_terminal_edit(command, cx);
            return true;
        }
        if self.pending_suggestion_pick {
            if key.key == "enter" && !key.modifiers.shift {
                if !event.is_held {
                    self.send_after_suggestion_pick = Some(if send { "send" } else { NEW_LINE });
                }
                return true;
            }
            self.pending_suggestion_pick = false;
            self.send_after_suggestion_pick = None;
        }
        self.update_suggestion_selection(cx);
        let suggestions = &self.snapshot["suggestions"];
        if suggestions.is_object()
            && (escape
                || suggestions["rows"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
                    && (matches!(key.key.as_str(), "up" | "down" | "tab")
                        || key.key == "enter" && !key.modifiers.shift))
        {
            self.suggestions.clear_hover();
            if matches!(key.key.as_str(), "enter" | "tab") {
                self.pending_suggestion_pick = true;
                self.send_after_suggestion_pick = None;
            }
            self.invoke(json!({"type":"suggestionKey","key":key.key}), cx);
            return true;
        }
        if bare
            && !key.modifiers.shift
            && (key.key == "up"
                && (self.draft.trim().is_empty() || self.snapshot["historyActive"] == true)
                || key.key == "down" && self.snapshot["historyActive"] == true)
        {
            self.invoke(json!({"type":"recallHistory","direction":key.key}), cx);
            return true;
        }
        if let Some(command) = super::edit_shortcuts::composer_line_command(key) {
            self.composer_line_edit(command, window, cx);
            return true;
        }
        if escape {
            if !self.cancel_dictation(cx) {
                self.page_box_event(PageBoxEvent::Cancelled, cx);
            }
            return true;
        }
        if send {
            if !event.is_held {
                self.submit_page_box(window, cx);
            }
            return true;
        }
        if key.key == "enter" && bare && !key.modifiers.shift {
            return super::keyboard::continue_list(&input, window, cx);
        }
        if key.key == "tab" && bare {
            if key.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            return true;
        }
        false
    }

    /// The empty field's words: a page box adds which chat it goes to.
    pub(super) fn page_box_placeholder<'a>(&self, words: &'a str) -> std::borrow::Cow<'a, str> {
        let mut hint = self.page_box_hint.chars();
        let Some(first) = hint.next().filter(|_| !words.is_empty()) else {
            return words.into();
        };
        let hint = crate::app::screenshot_mode::masked_string(format!(
            "{}{}",
            first.to_uppercase(),
            hint.as_str()
        ));
        format!("{words} {hint}").into()
    }

    /// Closes the box, as Escape does; the words stay in its draft.
    fn page_box_close_button(&self, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let hover = p.border;
        div()
            .id("page-change-close")
            .role(gpui::Role::Button)
            .aria_label("Close")
            .chat_cursor_pointer()
            .size(px(super::composer_rows::BUTTON_SIZE * p.scale))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded_full()
            .hover(move |style| style.bg(hover))
            .child(
                gpui::svg()
                    .path("titlebar/x.svg")
                    .size(px(16.0 * p.scale))
                    .text_color(p.muted),
            )
            .on_click(cx.listener(|chat, _, _, cx| {
                chat.cancel_dictation(cx);
                chat.page_box_event(PageBoxEvent::Cancelled, cx);
            }))
            .into_any_element()
    }

    /// The row under the text: close at the start, then attach, Dictate and Send.
    pub(super) fn page_box_toolbar(
        &self,
        p: &ChatAppearance,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let attach_bounds = self.composer_button_bounds.more_actions.clone();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(super::composer_rows::ROW_GAP * p.scale))
            .child(self.page_box_close_button(p, cx))
            .child(div().flex_1())
            .when(self.composer_control_available("attach"), |row| {
                row.child(
                    div()
                        .relative()
                        .child(self.host_button("attachPath", "titlebar/paperclip.svg", p, cx))
                        .child(
                            // The menu of what to attach opens at the button.
                            gpui::canvas(
                                move |bounds, _, _| attach_bounds.set(bounds),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        ),
                )
            })
            .when(self.composer_control_available("dictate"), |row| {
                let icon = if self.dictating(cx) {
                    "titlebar/player-stop.svg"
                } else {
                    "titlebar/microphone.svg"
                };
                row.child(self.host_button("dictate", icon, p, cx))
            })
            .child(self.render_send_control(p, window, cx))
            .into_any_element()
    }

    /// The whole view of a page box: the chat box and the listeners its keys, pastes and drops
    /// arrive through (`Render for NativeChatView` has the chat's).
    pub(super) fn render_page_box(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        super::zoom::register(cx);
        self.last_render = Some(web_time::Instant::now());
        self.note_drawn_in(window, cx);
        if self.focus_requested {
            // The page the reader pressed "Ask for changes" in still holds the keyboard.
            window.defer(cx, |window, _| super::focus::reclaim_keyboard_focus(window));
        }
        self.ensure_input_in_render(window, cx);
        self.release_held_send(window, cx);
        self.sync_chat_zoom();
        // The tag list and the picture viewer may rise over the page, up to the window's top.
        self.bounds
            .set(Bounds::new(gpui::Point::default(), window.viewport_size()));
        let p = ChatAppearance::current_with_glass(
            &self.snapshot,
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        let s = p.scale;
        let error = self.error.clone().map(|error| {
            let card = ghostex_gx_chat_core::session::error_card::error_card(&error, None);
            self.error_card("page-box-error", &card, Vec::new(), &p, cx)
        });
        let composer = self.render_composer(&p, window, cx);
        div()
            .id("native-page-change-box")
            .role(gpui::Role::Group)
            .aria_label("Ask for changes")
            .track_focus(&self.surface_focus)
            .tab_stop(false)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .font_family(p.font.clone())
            .text_size(px(14.0 * s))
            .line_height(px(22.75 * s))
            .text_color(p.primary)
            .on_action(cx.listener(Self::handle_action))
            .capture_any_mouse_down(|_, window, _| super::focus::reclaim_keyboard_focus(window))
            .capture_key_down(cx.listener(Self::composer_key_down))
            .composer_input_actions(cx)
            .capture_key_up(cx.listener(|chat, _, _, _| chat.composer_held_key = None))
            .on_modifiers_changed(cx.listener(|chat, _, _, _| chat.composer_chord_let_go = true))
            .capture_action(cx.listener(Self::composer_copy))
            .capture_action(cx.listener(Self::composer_cut))
            .capture_action(cx.listener(Self::composer_undo))
            .capture_action(cx.listener(Self::composer_redo))
            .capture_action(cx.listener(Self::note_paste_started))
            .on_drop(cx.listener(Self::drop_composer_files))
            .children(error.map(|error| div().px(px(16.0 * s)).child(error)))
            .child(composer)
            .into_any_element()
    }
}
