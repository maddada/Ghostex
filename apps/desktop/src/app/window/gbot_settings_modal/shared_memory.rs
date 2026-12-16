//! The Memory tab's "Shared by all GBots" section: the shared preferences every GBot reads
//! (`<app data>/gbots/PREFERENCES.md`), shown and edited in one place from any bot's settings.
//!
//! CDXC:GBots 2026-12-10 DECISION in packages/gx-core/src/sidebar_view/gbots.rs: each bot keeps its
//! own memory, and "we also need global memory for all bots in 1 place too".
//! SEE-ALSO: server/src/gbots/memory/prefs.rs (`prefsShow`, `prefsSet`), apps/desktop/src/app/gbot_settings_modal_lifecycle.rs (the gxserver call).
use super::super::native_modal_kit::*;
use super::memory::small_button;
use super::parts::section;
use super::window::{GbotSettingsModalCommand, GpuiGbotSettingsModalWindow};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement,
    ParentElement as _, Styled as _, WeakEntity, Window, div, px,
};
use gpui_component::input::TextareaState;
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

/// The section's state inside the window.
#[derive(Default)]
pub(crate) struct GbotSharedMemory {
    /// `prefsShow`'s `preferences` as last read; `None` until then.
    shown: Option<Value>,
    requested: bool,
    busy: bool,
    editing: bool,
    error: Option<String>,
    input: Option<Entity<TextareaState>>,
}

/// Where the shared memory's answer goes: the window that asked.
pub(crate) struct GbotSharedMemoryReply {
    view: WeakEntity<GpuiGbotSettingsModalWindow>,
    window: AnyWindowHandle,
}

impl GbotSharedMemoryReply {
    /// Hands the window `preferences` as gxserver answered it, or its refusal.
    pub(crate) fn finish(self, result: Result<Value, String>, cx: &mut App) {
        let view = self.view;
        let _ = self.window.update(cx, |_root, _window, cx| {
            view.update(cx, |modal, cx| modal.finish_shared_memory(result, cx))
        });
    }
}

impl GpuiGbotSettingsModalWindow {
    fn shared_memory_op(&mut self, text: Option<String>, window: &Window, cx: &mut Context<Self>) {
        self.shared_memory.busy = true;
        self.shared_memory.error = None;
        cx.notify();
        let reply = GbotSharedMemoryReply {
            view: cx.entity().downgrade(),
            window: window.window_handle(),
        };
        (self.host)(GbotSettingsModalCommand::SharedMemory { text, reply }, cx);
    }

    /// Reads the shared memory the first time the Memory tab shows.
    pub(super) fn ensure_shared_memory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shared_memory.requested {
            return;
        }
        self.shared_memory.requested = true;
        self.shared_memory_op(None, window, cx);
    }

    fn finish_shared_memory(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        self.shared_memory.busy = false;
        match result {
            Ok(shown) => {
                self.shared_memory.shown = Some(shown);
                self.shared_memory.editing = false;
            }
            Err(message) => self.shared_memory.error = Some(message),
        }
        cx.notify();
    }

    fn shared_text(&self) -> String {
        self.shared_memory
            .shown
            .as_ref()
            .and_then(|shown| shown["text"].as_str())
            .unwrap_or_default()
            .to_string()
    }

    fn start_shared_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.shared_text();
        let input = self
            .shared_memory
            .input
            .get_or_insert_with(|| {
                cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("e.g. - Call me Sam. I'm in Berlin (CET). Keep answers short.")
                })
            })
            .clone();
        input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        self.shared_memory.editing = true;
        self.shared_memory.error = None;
        cx.notify();
    }

    fn save_shared_memory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.shared_memory.input else {
            return;
        };
        let text = input.read(cx).value().to_string();
        self.shared_memory_op(Some(text), window, cx);
    }

    pub(super) fn render_shared_memory(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let state = &self.shared_memory;
        let busy = state.busy;
        let mut buttons = h_flex().gap(px(8.0)).flex_shrink_0();
        let body: AnyElement = match (&state.input, state.editing) {
            (Some(input), true) => {
                buttons = buttons
                    .child(small_button(
                        &p,
                        "gbot-shared-memory-cancel".into(),
                        "Cancel",
                        busy,
                        cx.listener(|this, _, _, cx| {
                            this.shared_memory.editing = false;
                            this.shared_memory.error = None;
                            cx.notify();
                        }),
                    ))
                    .child(small_button(
                        &p,
                        "gbot-shared-memory-save".into(),
                        if busy { "Saving…" } else { "Save" },
                        busy,
                        cx.listener(|this, _, window, cx| this.save_shared_memory(window, cx)),
                    ));
                v_flex()
                    .w_full()
                    .line_height(px(20.3))
                    .child(modal_text_area(
                        &self.kit,
                        input,
                        Some(160.0),
                        busy,
                        window,
                        cx,
                    ))
                    .into_any_element()
            }
            _ => {
                buttons = buttons.child(small_button(
                    &p,
                    "gbot-shared-memory-edit".into(),
                    "Edit",
                    busy || state.shown.is_none(),
                    cx.listener(|this, _, window, cx| this.start_shared_edit(window, cx)),
                ));
                let text = match &state.shown {
                    None if busy => "Reading…".to_string(),
                    None => String::new(),
                    Some(_) => {
                        let text = self.shared_text();
                        if text.trim().is_empty() {
                            "(Empty)".to_string()
                        } else {
                            text.trim_end().to_string()
                        }
                    }
                };
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .bg(hsla(p.input_background()))
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(hsla(p.foreground))
                    .child(crate::app::screenshot_mode::masked_string(text))
                    .into_any_element()
            }
        };
        let head = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.5))
                    .line_height(px(17.5))
                    .text_color(hsla(p.muted))
                    .child("What every GBot knows about you: names, time zone, how you like answers. Each bot also keeps its own memory above."),
            )
            .child(buttons);
        let rows = vec![
            v_flex()
                .w_full()
                .px(px(20.0))
                .py(px(14.0))
                .gap(px(12.0))
                .child(head)
                .child(body)
                .when_some(state.error.clone(), |this, error| {
                    this.child(modal_error(&self.kit, error))
                })
                .into_any_element(),
        ];
        section(&p, "Shared by all GBots", rows)
    }
}
