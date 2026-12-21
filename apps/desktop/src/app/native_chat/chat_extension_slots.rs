//! The chat extension slots above the chat box: each slot of the open chat (the document's
//! `chatExtensionSlots`) is a small HTML page gxserver serves, drawn as a windowless page
//! (app/element/offscreen_page.rs) in a hairline frame. A page's `ghostex.send(data)` goes to
//! gxserver's `chat/slotMessage` with the chat box's draft as it is now; the answer goes back to
//! the page and its effects to the chat (`on_effects`). `ghostex.resize(height)` changes the
//! slot's height (24 to 320). The page gets the chat's theme before it loads and again when it
//! changes.
//!
//! The GPUI web build draws no slots (the same rule as an extension's web blocks: desktop and
//! phone only), so its `render_chat_extension_slots` draws nothing.
//!
//! SEE-ALSO: packages/gx-protocol/src/chat_extension.rs (the wire types and the user's decision),
//! cef/offscreen_slot_bridge.rs (the page's host object and message shapes),
//! apps/mobile/app/src/chat/native/extensions/ (the phone's slots).

use ghostex_gx_protocol::chat_extension::{ChatExtensionDraft, ChatExtensionResponse};
use gpui::{AnyElement, App, Window};
use serde::{Deserialize, Serialize};
use std::rc::Rc;

use super::appearance::ChatAppearance;

/// One slot of the open chat, as the chat document lists it (`chatExtensionSlots`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatExtensionSlotView {
    pub(crate) extension: String,
    pub(crate) id: String,
    pub(crate) title: String,
    /// Height in points, 24 to 320.
    pub(crate) height: u32,
    /// The page loads again when this moves.
    pub(crate) revision: u64,
    /// The page: relative to gxserver's origin (`/api/ext/v1/chat/slot?…`) or absolute.
    pub(crate) url: String,
}

/// The chat box's draft as it is when a slot sends (read at send time, not at draw time).
pub(crate) type ChatExtensionDraftReader = Rc<dyn Fn(&App) -> ChatExtensionDraft>;
/// An answer for the chat to apply (`replaceDraft`, `insertDraft`, `toast`); a failed call comes
/// as `ok: false` with its message.
pub(crate) type ChatExtensionEffectsHandler =
    Rc<dyn Fn(ChatExtensionResponse, &mut Window, &mut App)>;

/// The slot strip of chat `session` (`<projectId>:<sessionId>`), or `None` when it has no slots
/// (and always in the web build).
#[cfg(all(
    not(ghostex_web),
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
pub(crate) fn render_chat_extension_slots(
    slots: &[ChatExtensionSlotView],
    session: &str,
    appearance: &ChatAppearance,
    draft: ChatExtensionDraftReader,
    on_effects: ChatExtensionEffectsHandler,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    desktop::render(slots, session, appearance, draft, on_effects, window, cx)
}

#[cfg(not(all(
    not(ghostex_web),
    any(target_os = "macos", target_os = "windows", target_os = "linux")
)))]
pub(crate) fn render_chat_extension_slots(
    slots: &[ChatExtensionSlotView],
    session: &str,
    appearance: &ChatAppearance,
    draft: ChatExtensionDraftReader,
    on_effects: ChatExtensionEffectsHandler,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let _ = (slots, session, appearance, draft, on_effects, window, cx);
    None
}

#[cfg(all(
    not(ghostex_web),
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
mod desktop {
    use super::*;
    use crate::app::element::offscreen_page::offscreen_page;
    use crate::app::helpers::{
        GPUI_GXSERVER_LOCAL_API_HOST, GXSERVER_BACKGROUND_RESTART_WAIT,
        gpui_local_gxserver_api_port, gxserver_post_typed_operation_waiting_out_restart,
    };
    use ghostex_gx_protocol::chat_extension::ChatExtensionSlotMessageRequest;
    use gpui::{
        AppContext as _, ElementId, Hsla, IntoElement as _, ParentElement as _, Styled as _, div,
        px,
    };
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::time::Duration;

    /// gxserver's route for a slot page's message (CONTRACT.md "Wire types").
    const SLOT_MESSAGE_ENDPOINT: &str = "/api/ext/v1/chat/slotMessage";
    /// An extension's handler has 30 s; the call waits a little longer than that.
    const SLOT_MESSAGE_TIMEOUT: Duration = Duration::from_secs(40);
    const SLOT_HEIGHT_MIN: u32 = 24;
    const SLOT_HEIGHT_MAX: u32 = 320;
    const SLOT_CORNER_RADIUS: f32 = 8.0;

    /// Heights pages asked for with `ghostex.resize`, by slot and revision.
    #[derive(Default)]
    struct SlotHeights(HashMap<String, u32>);

    pub(super) fn render(
        slots: &[ChatExtensionSlotView],
        session: &str,
        appearance: &ChatAppearance,
        draft: ChatExtensionDraftReader,
        on_effects: ChatExtensionEffectsHandler,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if slots.is_empty() {
            return None;
        }
        let heights = window.use_keyed_state(
            ElementId::Name(format!("chat-extension-slot-heights:{session}").into()),
            cx,
            |_, _| SlotHeights::default(),
        );
        let theme = slot_theme(appearance);
        let mut strip = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0 * appearance.scale));
        for slot in slots {
            let key = format!("{}/{}@{}", slot.extension, slot.id, slot.revision);
            let height = heights
                .read(cx)
                .0
                .get(&key)
                .copied()
                .unwrap_or(slot.height)
                .clamp(SLOT_HEIGHT_MIN, SLOT_HEIGHT_MAX) as f32
                * appearance.scale;
            let page = offscreen_page(
                ElementId::Name(
                    format!(
                        "chat-extension-slot:{session}:{}:{}",
                        slot.extension, slot.id
                    )
                    .into(),
                ),
                slot_url(&slot.url),
                px(height),
            )
            .revision(slot.revision)
            .theme(theme.clone())
            .background(appearance.background)
            .corner_radius(px(SLOT_CORNER_RADIUS * appearance.scale - 1.0))
            .on_message({
                let slot = slot.clone();
                let session = session.to_string();
                let draft = draft.clone();
                let on_effects = on_effects.clone();
                let heights = heights.clone();
                move |message, handle, window, cx| match message.get("type").and_then(Value::as_str)
                {
                    Some("send") => {
                        let request = ChatExtensionSlotMessageRequest {
                            extension: slot.extension.clone(),
                            slot: slot.id.clone(),
                            session: session.clone(),
                            data: message.get("data").cloned().unwrap_or(Value::Null),
                            draft: draft(cx),
                        };
                        let id = message.get("id").cloned().unwrap_or(Value::Null);
                        let on_effects = on_effects.clone();
                        let answer =
                            cx.background_spawn(async move { post_slot_message(&request) });
                        window
                            .spawn(cx, async move |cx| {
                                let response = answer.await;
                                let _ = cx.update(|window, cx| {
                                    handle.post(
                                        &json!({ "type": "reply", "id": id, "response": response }),
                                        cx,
                                    );
                                    on_effects(response, window, cx);
                                });
                            })
                            .detach();
                    }
                    Some("resize") => {
                        let Some(height) = message.get("height").and_then(Value::as_f64) else {
                            return;
                        };
                        let height =
                            (height.round() as u32).clamp(SLOT_HEIGHT_MIN, SLOT_HEIGHT_MAX);
                        let key = format!("{}/{}@{}", slot.extension, slot.id, slot.revision);
                        heights.update(cx, |heights, cx| {
                            if heights.0.insert(key, height) != Some(height) {
                                cx.notify();
                            }
                        });
                    }
                    _ => {}
                }
            });
            strip = strip.child(
                div()
                    .w_full()
                    .border_1()
                    .border_color(appearance.border)
                    .rounded(px(SLOT_CORNER_RADIUS * appearance.scale))
                    .overflow_hidden()
                    .child(page),
            );
        }
        Some(strip.into_any_element())
    }

    /// A relative slot path is on the local gxserver.
    fn slot_url(url: &str) -> String {
        if url.starts_with("http://") || url.starts_with("https://") {
            return url.to_string();
        }
        let path = if url.starts_with('/') {
            url.to_string()
        } else {
            format!("/{url}")
        };
        format!(
            "http://{GPUI_GXSERVER_LOCAL_API_HOST}:{}{path}",
            gpui_local_gxserver_api_port()
        )
    }

    fn css(color: Hsla) -> String {
        let rgba = gpui::Rgba::from(color);
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            channel(rgba.r),
            channel(rgba.g),
            channel(rgba.b),
            channel(rgba.a)
        )
    }

    /// `ghostex.theme`: `{dark, accent, background, foreground, muted, border, font}`.
    fn slot_theme(appearance: &ChatAppearance) -> Value {
        json!({
            "dark": !appearance.light,
            "accent": css(appearance.accent),
            "background": css(appearance.background.opacity(1.0)),
            "foreground": css(appearance.foreground),
            "muted": css(appearance.muted),
            "border": css(appearance.border),
            "font": appearance.font,
        })
    }

    /// CDXC:Extensions 2026-12-09 WHY:
    /// The call goes through the app's one gxserver door (`gxserver_post_typed_operation…`: the owner token, the account check on the port, riding out a gxserver restart), which sends the typed-operation envelope `{protocolVersion, params}`; gxserver's slot route reads `params` when present. The answer is read either bare (`ChatExtensionResponse`) or inside the RPC envelope's `result`. Runs on a background thread: the call blocks until the extension's handler finishes.
    fn post_slot_message(request: &ChatExtensionSlotMessageRequest) -> ChatExtensionResponse {
        let failed = |message: String| ChatExtensionResponse {
            ok: false,
            effects: Vec::new(),
            message: Some(message),
        };
        let params = match serde_json::to_value(request) {
            Ok(params) => params,
            Err(error) => return failed(error.to_string()),
        };
        let (status, body) = match gxserver_post_typed_operation_waiting_out_restart(
            SLOT_MESSAGE_ENDPOINT,
            &params,
            SLOT_MESSAGE_TIMEOUT,
            GXSERVER_BACKGROUND_RESTART_WAIT,
        ) {
            Ok(answer) => answer,
            Err(message) => return failed(message),
        };
        let mut answer: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let message = answer
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string);
        if answer.get("result").is_some_and(Value::is_object) {
            answer = answer["result"].take();
        }
        match serde_json::from_value::<ChatExtensionResponse>(answer) {
            Ok(response) if (200..300).contains(&status) => response,
            Ok(response) if response.message.is_some() => response,
            _ => failed(
                message.unwrap_or_else(|| "The extension didn't answer. Try again.".to_string()),
            ),
        }
    }
}
