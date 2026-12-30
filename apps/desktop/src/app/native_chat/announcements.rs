//! Screen reader live region for the native GPUI chat (desktop and web build).
//!
//! Reads `snapshot["announcement"]` produced by `packages/gx-chat-core/src/announcements.rs`:
//! - Desktop (macOS VoiceOver, Linux AT-SPI/Orca, Windows UIA/NVDA): renders a zero-size, invisible
//!   GPUI element whose AccessKit node sets `Live::Polite` / `Live::Assertive`, `live_atomic`,
//!   `label` (for Linux/Windows and `window.gpuiA11y.snapshot()`), and `value` (for macOS
//!   `NSAccessibilityAnnouncementRequestedNotification`). Each new announcement `seq` gets its own
//!   node id so repeated identical phrases (like two consecutive "Claude replied" turns) still
//!   announce, while unchanged frames keep the same id and never re-announce.
//! - Browser build (`apps/gpui-web`): in addition to the mirrored `role="status"` node in
//!   `window.gpuiA11y.snapshot()`, keeps a visually-hidden DOM live region
//!   (`#ghostex-chat-live-region`, `role="status"`, `aria-live="polite"`, `aria-atomic="true"`) so
//!   browser screen readers speak each new announcement without patching `.dependencies/zed`.

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, Position, Style, Window, px,
};

use super::state::NativeChatView;

/// The active announcement currently exposed to assistive technology by this view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ActiveAnnouncement {
    pub(super) seq: u64,
    pub(super) text: String,
    pub(super) assertive: bool,
}

impl NativeChatView {
    /// Updates pane focus and forwards it to the chat core so announcements fire only for the open,
    /// focused chat.
    pub(crate) fn set_pane_focused(&mut self, focused: bool) {
        if self.pane_focused == focused {
            return;
        }
        self.pane_focused = focused;
        if !focused {
            // Its button may come up over another chat, which this one never hears of.
            self.queue_drag.let_go();
        }
        if let Some(runtime) = self.runtime.as_ref() {
            runtime.set_focused(focused);
        }
    }

    /// Resets per-view announcement tracking when rebinding to a newly launched session.
    pub(super) fn reset_announcements(&mut self) {
        self.last_announced_seq = None;
        self.active_announcement = None;
    }

    /// Consumes `snapshot["announcement"]`, speaking each new `seq` once while this chat is focused.
    pub(super) fn sync_announcement(&mut self) {
        let parsed = parse_announcement(&self.snapshot);
        let Some(last) = self.last_announced_seq else {
            // Baseline on mount/rebind: do not speak an announcement that fired before this view
            // attached to a retained core.
            self.last_announced_seq = Some(parsed.as_ref().map_or(0, |a| a.seq));
            return;
        };
        let Some(next) = parsed else {
            return;
        };
        if next.seq <= last {
            return;
        }
        self.last_announced_seq = Some(next.seq);
        if !self.pane_focused || next.text.is_empty() {
            return;
        }
        #[cfg(all(ghostex_web, target_family = "wasm"))]
        web_live_region::announce(next.seq, &next.text, next.assertive);
        self.active_announcement = Some(next);
    }

    /// Zero-size invisible GPUI element exposing the AccessKit live region for this chat.
    pub(super) fn render_live_announcement(&self) -> LiveAnnouncementElement {
        #[cfg(all(ghostex_web, target_family = "wasm"))]
        web_live_region::ensure_mounted();

        match self.active_announcement.as_ref() {
            Some(announcement) => LiveAnnouncementElement {
                id: ("chat-live-region", announcement.seq).into(),
                text: Some(announcement.text.clone()),
                assertive: announcement.assertive,
            },
            None => LiveAnnouncementElement {
                id: "chat-live-region".into(),
                text: None,
                assertive: false,
            },
        }
    }
}

fn parse_announcement(snapshot: &serde_json::Value) -> Option<ActiveAnnouncement> {
    let obj = snapshot.get("announcement")?.as_object()?;
    let seq = obj.get("seq")?.as_u64()?;
    let text = obj.get("text")?.as_str()?.trim();
    if seq == 0 || text.is_empty() {
        return None;
    }
    let assertive = obj.get("politeness").and_then(serde_json::Value::as_str) == Some("assertive");
    Some(ActiveAnnouncement {
        seq,
        text: text.to_string(),
        assertive,
    })
}

/// Invisible, zero-layout GPUI element whose AccessKit node acts as a live region across macOS,
/// Linux, Windows, and the GPUI web accessibility mirror.
pub(super) struct LiveAnnouncementElement {
    id: ElementId,
    text: Option<String>,
    assertive: bool,
}

impl IntoElement for LiveAnnouncementElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LiveAnnouncementElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        style.size.width = px(0.0).into();
        style.size.height = px(0.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn a11y_role(&self) -> Option<gpui::Role> {
        Some(gpui::Role::Status)
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        node.set_live(if self.assertive {
            gpui::accesskit::Live::Assertive
        } else {
            gpui::accesskit::Live::Polite
        });
        node.set_live_atomic();
        if let Some(text) = self.text.as_ref() {
            // `label` feeds Linux AT-SPI, Windows UIA, and `window.gpuiA11y.snapshot()`;
            // `value` feeds macOS `NSAccessibilityAnnouncementRequestedNotification`.
            node.set_label(text.clone());
            node.set_value(text.clone());
        }
    }
}

#[cfg(all(ghostex_web, target_family = "wasm"))]
mod web_live_region {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    const LIVE_REGION_ID: &str = "ghostex-chat-live-region";

    /// Ensures the visually-hidden DOM live region exists before the first announcement so
    /// browser screen readers observe subsequent text updates.
    pub(super) fn ensure_mounted() -> Option<web_sys::Element> {
        let document = web_sys::window()?.document()?;
        if let Some(existing) = document.get_element_by_id(LIVE_REGION_ID) {
            return Some(existing);
        }
        let body = document.body()?;
        let el = document.create_element("div").ok()?;
        el.set_id(LIVE_REGION_ID);
        let _ = el.set_attribute("role", "status");
        let _ = el.set_attribute("aria-live", "polite");
        let _ = el.set_attribute("aria-atomic", "true");
        let _ = el.set_attribute(
            "style",
            "position:fixed;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap;border:0;pointer-events:none;",
        );
        body.append_child(&el).ok()?;
        Some(el)
    }

    /// Updates the DOM live region text for browser screen readers. When identical text repeats,
    /// clears first and writes on a short timer so assistive technology re-announces it.
    pub(super) fn announce(seq: u64, text: &str, assertive: bool) {
        let Some(el) = ensure_mounted() else {
            return;
        };
        let _ = el.set_attribute("data-announcement-seq", &seq.to_string());
        let _ = el.set_attribute(
            "data-announcement-politeness",
            if assertive { "assertive" } else { "polite" },
        );
        let same_text = el.text_content().as_deref() == Some(text);
        if same_text {
            el.set_text_content(Some(""));
            if let Some(window) = web_sys::window() {
                let text = text.to_string();
                let el_clone = el.clone();
                let seq_str = seq.to_string();
                let cb = Closure::once(move || {
                    if el_clone.get_attribute("data-announcement-seq").as_deref()
                        == Some(seq_str.as_str())
                    {
                        el_clone.set_text_content(Some(&text));
                    }
                });
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    cb.as_ref().unchecked_ref(),
                    20,
                );
                cb.forget();
                return;
            }
        }
        el.set_text_content(Some(text));
    }
}
