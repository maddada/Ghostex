//! Chat extensions in the desktop chat (and the web build, which compiles this file): the
//! Extensions pill's menu, drawn in the chat's own window over the chat box in the chat menus'
//! look, the actions' keys, and the Undo toast an answer asks for. What the rows are, when the
//! pill shows and what an answer does are gx-chat-core's (`extras/chat_extensions.rs`); the slots
//! above the chat box are drawn by `chat_extension_slots.rs`.
//!
//! CDXC:Extensions 2026-12-09 WHY:
//! The menu opens over the chat box inside the chat's window (`deferred(anchored)`, as Send's
//! popup in send_popup.rs) rather than as a menu window: floating pieces draw inside their window
//! (CDXC 2026-11-29 in ai/ui-rules.md), and the slots above the chat box are windowless pages the menu
//! can draw over.
//! SEE-ALSO: packages/gx-chat-core/src/extras/chat_extensions.rs,
//! apps/mobile/app/src/chat/native/extensions/ (the phone's sheet).

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::menu_press::MenuClosed;
use ghostex_gx_chat_core::extras::chat_extensions::EXTENSIONS_PILL;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, anchored, deferred, div, px, svg,
};
use serde_json::{Value, json};

const PADDING: f32 = 6.0;
const ROW_GAP: f32 = 2.0;
const ROW_HEIGHT: f32 = 34.0;
const WIDTH: f32 = 260.0;
/// How long an Undo toast shows when the core gives no time left.
const UNDO_TOAST_MS: u64 = 8_000;

/// The pill's menu-toggle key (chat_pills.rs `trigger_id`).
pub(super) const EXTENSIONS_TRIGGER: &str = "chat-pill-extensions";

/// The pill's menu, and the last Undo toast raised.
#[derive(Default)]
pub(crate) struct ChatExtensionsView {
    open: bool,
    /// When a press outside closed the menu, so the same press landing on the pill does not open
    /// it again.
    closed_outside: Option<MenuClosed>,
    raised_undo: Option<u64>,
}

/// An action's Lucide icon, when the app ships one by that name; sparkles otherwise.
fn row_icon(name: &str) -> &'static str {
    match name {
        "wand" | "wand-2" | "wand-sparkles" => "titlebar/wand.svg",
        "puzzle" => "titlebar/puzzle.svg",
        "zap" | "bolt" => "titlebar/bolt.svg",
        "lightbulb" | "bulb" => "titlebar/bulb.svg",
        "list" => "titlebar/list.svg",
        "list-checks" | "list-check" => "titlebar/list-check.svg",
        "message-square" | "message-circle" | "message" => "titlebar/message.svg",
        "pencil" | "pen" => "titlebar/pencil.svg",
        "search" => "titlebar/search.svg",
        "star" => "titlebar/star.svg",
        "rocket" => "titlebar/rocket.svg",
        "brain" => "titlebar/brain.svg",
        "bot" | "robot" => "titlebar/robot.svg",
        "quote" => "titlebar/quote.svg",
        "languages" | "type" | "typography" => "titlebar/typography.svg",
        "wrap-text" | "text-wrap" => "titlebar/text-wrap.svg",
        "replace" => "titlebar/replace.svg",
        "send" => "titlebar/send.svg",
        "code" => "titlebar/code.svg",
        _ => "titlebar/sparkles.svg",
    }
}

/// `mod+e` as the keystroke it names: `mod` is Cmd on macOS, Ctrl elsewhere.
fn key_matches(chord: &str, key: &gpui::Keystroke) -> bool {
    let mac = super::keyboard::chat_mac_keys();
    let mut parts: Vec<String> = chord
        .split('+')
        .map(|part| part.trim().to_ascii_lowercase())
        .collect();
    let Some(name) = parts.pop().filter(|name| !name.is_empty()) else {
        return false;
    };
    let (mut platform, mut control, mut alt, mut shift) = (false, false, false, false);
    for part in parts {
        match part.as_str() {
            "mod" if mac => platform = true,
            "mod" => control = true,
            "cmd" | "meta" | "super" => platform = true,
            "ctrl" | "control" => control = true,
            "alt" | "option" | "opt" => alt = true,
            "shift" => shift = true,
            _ => return false,
        }
    }
    key.key.eq_ignore_ascii_case(&name)
        && key.modifiers.platform == platform
        && key.modifiers.control == control
        && key.modifiers.alt == alt
        && key.modifiers.shift == shift
}

/// The chord's label as the chat's menus write keys (`mod` as Cmd or Ctrl).
fn key_label(chord: &str) -> String {
    let mac = super::keyboard::chat_mac_keys();
    let chord = chord
        .split('+')
        .map(|part| match part.trim() {
            "mod" if mac => "cmd",
            "mod" => "ctrl",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+");
    super::keyboard::chat_chord_label(&chord)
}

/// A chat notice's title and detail in the app's language: the ones an extension's refused or failed
/// action raises (gx-chat-core `extras/chat_extensions.rs`), and any other the app has a translation for.
/// The rest stays as it came.
pub(super) fn translated_notice(title: String, detail: String) -> (String, String) {
    // A long action title leaves the whole message in the title (`toast_title_and_detail`).
    let (title, detail) = match title.split_once(" didn't finish. ") {
        Some((extension, reason)) if detail.is_empty() => {
            (format!("{extension} didn't finish"), format!("{reason}."))
        }
        _ => (title, detail),
    };
    let title = match title.strip_suffix(" didn't finish") {
        Some(extension) => {
            ghostex_i18n::tr_args("{extension} didn't finish", &[("extension", extension)])
        }
        // The toast of a press that came too late (gx-chat-core `composer/queue_early.rs`).
        None => ghostex_i18n::tr(&title).to_owned(),
    };
    let detail = ghostex_i18n::tr(&detail).to_owned();
    (title, detail)
}

impl NativeChatView {
    fn chat_extensions_pill(&self) -> Option<&Value> {
        self.snapshot["chatPills"]
            .as_array()?
            .iter()
            .find(|pill| pill["id"] == EXTENSIONS_PILL)
    }

    pub(super) fn chat_extensions_menu_open(&self) -> bool {
        self.chat_extensions.open
    }

    /// A click (or right-click) on the Extensions pill opens or shuts its menu.
    pub(super) fn toggle_chat_extensions_menu(&mut self, cx: &mut Context<Self>) {
        let just_closed = self
            .chat_extensions
            .closed_outside
            .take()
            .is_some_and(MenuClosed::by_this_press);
        self.chat_extensions.open = !self.chat_extensions.open && !just_closed;
        cx.notify();
    }

    fn close_chat_extensions_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.chat_extensions.open) {
            return false;
        }
        cx.notify();
        true
    }

    /// An action's own key (`mod+e`), early in the chat's key chain; Escape closes the open menu.
    pub(super) fn chat_extension_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        if key.key == "escape" && self.close_chat_extensions_menu(cx) {
            return true;
        }
        if event.is_held || !(key.modifiers.platform || key.modifiers.control || key.modifiers.alt)
        {
            return false;
        }
        let Some(command) = self.chat_extensions_pill().and_then(|pill| {
            pill["menu"].as_array()?.iter().find_map(|row| {
                let chord = row["key"].as_str()?;
                (row["disabled"] != true && key_matches(chord, key)).then(|| row["command"].clone())
            })
        }) else {
            return false;
        };
        self.close_chat_extensions_menu(cx);
        self.invoke(command, cx);
        true
    }

    /// Raises the toast with Undo an extension's answer asked for (gx-chat-core
    /// `chatExtensionUndo`), once per id; its Undo runs the core's command in this chat.
    pub(super) fn sync_chat_extension_undo_toast(&mut self, cx: &mut Context<Self>) {
        let undo = self.snapshot["chatExtensionUndo"].clone();
        let Some(id) = undo["id"].as_u64() else {
            return;
        };
        if self.chat_extensions.raised_undo == Some(id) {
            return;
        }
        self.chat_extensions.raised_undo = Some(id);
        let remaining = undo["remainingMs"].as_u64().unwrap_or(UNDO_TOAST_MS);
        if remaining < 500 {
            return;
        }
        cx.emit(super::state::NativeChatEvent::Host(json!({
            "type": "toast",
            "toastId": "chat-extension-undo",
            "level": "success",
            "title": undo["text"],
            "durationMs": remaining,
            "chatUndo": undo["command"],
        })));
    }

    /// The menu, hung from the pill's top left (the pill draws this as its child), over the chat
    /// box and unclipped by the pills strip.
    pub(super) fn render_chat_extensions_menu(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.chat_extensions.open {
            return None;
        }
        let rows = self.chat_extensions_pill()?["menu"].as_array()?.clone();
        let s = p.scale;
        let glass = super::option_menu::ChatMenuGlass::in_window(p);
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let label = row["label"].as_str().unwrap_or_default().to_string();
                if row["heading"] == true {
                    return div()
                        .px(px(10.0 * s))
                        .pt(px(if index == 0 { 2.0 } else { 6.0 } * s))
                        .pb(px(2.0 * s))
                        .text_size(px(11.5 * s))
                        .text_color(glass.ink.opacity(0.58))
                        .child(label)
                        .into_any_element();
                }
                let enabled = row["disabled"] != true;
                let command = row["command"].clone();
                let keys = row["key"].as_str().map(key_label).unwrap_or_default();
                let icon = row_icon(row["icon"].as_str().unwrap_or_default());
                div()
                    .id(SharedString::from(format!("chat-extensions-menu:{index}")))
                    .role(gpui::Role::MenuItem)
                    .aria_label(SharedString::from(label.clone()))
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
                    .when(enabled, |row| {
                        let hover = glass.hover;
                        row.hover(move |style| style.bg(hover))
                            .chat_cursor_pointer()
                            .on_click(cx.listener(move |chat, _, _, cx| {
                                cx.stop_propagation();
                                chat.close_chat_extensions_menu(cx);
                                chat.invoke(command.clone(), cx);
                            }))
                    })
                    .child(
                        svg()
                            .path(icon)
                            .flex_shrink_0()
                            .size(px(14.0 * s))
                            .text_color(glass.ink),
                    )
                    .child(div().flex_1().min_w_0().overflow_hidden().child(label))
                    .when(!keys.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.0 * s))
                                .text_color(glass.ink.opacity(0.58))
                                .child(keys),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let menu = div()
            .id("chat-extensions-menu")
            .role(gpui::Role::Menu)
            .aria_label("Extensions")
            .w(px(WIDTH * s))
            .flex()
            .flex_col()
            .gap(px(ROW_GAP * s))
            .p(px(PADDING * s))
            .rounded(glass.radius)
            .border_1()
            .border_color(glass.edge)
            // Opaque, as every card drawn over the chat's own content is.
            .bg(p.over_content_fill(p.menu_opaque().alpha(1.0)))
            .text_color(glass.ink)
            .text_size(px(13.0 * s))
            .line_height(px(18.2 * s))
            .occlude()
            .on_mouse_down_out(cx.listener(|chat, _: &gpui::MouseDownEvent, _, cx| {
                if chat.close_chat_extensions_menu(cx) {
                    chat.chat_extensions.closed_outside = Some(MenuClosed::now());
                }
            }))
            .children(rows);
        Some(
            div()
                .absolute()
                .top(px(-6.0 * s))
                .left(px(0.0))
                .size_0()
                .child(
                    deferred(
                        anchored()
                            .anchor(gpui::Anchor::BottomLeft)
                            .snap_to_window_with_margin(px(8.0 * s))
                            .child(menu),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    /// The slot strip above the chat box (`chat_extension_slots.rs` draws it). A slot's answer goes
    /// back to the core with the draft its request carried, so a draft changed meanwhile asks
    /// before it is replaced.
    pub(super) fn render_chat_extension_slot_strip(
        &mut self,
        p: &ChatAppearance,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use super::chat_extension_slots::{
            ChatExtensionDraftReader, ChatExtensionEffectsHandler, ChatExtensionSlotView,
            render_chat_extension_slots,
        };
        use std::{cell::RefCell, rc::Rc};
        let raw_slots = self
            .snapshot
            .get("chatExtensionSlots")
            .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))?;
        let slots: Vec<ChatExtensionSlotView> = serde_json::from_value(raw_slots.clone()).ok()?;
        let session = format!("{}:{}", self.config.project_id, self.config.session_id);
        let sent = Rc::new(RefCell::new(String::new()));
        let input = self.input.clone();
        let draft: ChatExtensionDraftReader = {
            let sent = sent.clone();
            Rc::new(move |cx: &gpui::App| {
                let (text, caret) = input
                    .as_ref()
                    .map(|input| {
                        let input = input.read(cx);
                        (input.value().to_string(), input.selected_range().end)
                    })
                    .unwrap_or_default();
                let caret = text
                    .get(..caret)
                    .map_or(0, |head| head.encode_utf16().count());
                *sent.borrow_mut() = text.clone();
                ghostex_gx_protocol::chat_extension::ChatExtensionDraft {
                    text,
                    caret: caret as u64,
                    revision: 0,
                }
            })
        };
        // The answer does not name its slot, so its notices name the extension only when one
        // extension owns every slot ("The extension" otherwise).
        let extension = slots
            .iter()
            .all(|slot| slot.extension == slots[0].extension)
            .then(|| slots[0].extension.clone())
            .unwrap_or_default();
        let chat = cx.entity().downgrade();
        let on_effects: ChatExtensionEffectsHandler = Rc::new(move |response, _window, cx| {
            let mut command = json!({
                "type": "applyChatExtensionEffects",
                "extension": extension,
                "effects": response.effects,
                "draftText": sent.borrow().clone(),
            });
            if !response.ok {
                command["error"] = json!(response.message.clone().unwrap_or_default());
            }
            let _ = chat.update(cx, |chat, cx| chat.invoke(command, cx));
        });
        render_chat_extension_slots(&slots, &session, p, draft, on_effects, window, cx)
    }
}
