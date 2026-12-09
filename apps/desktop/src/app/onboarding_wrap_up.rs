//! What follows onboarding once it closes: the "Change how Ghostex looks?" question, then the
//! "How Ghostex works" Live page (gxserver `/api/openGhostexWayPage`), each from a draw with
//! Ghostex in front and nothing else open (render/root.rs, and `release_popups_held_for_return`
//! when the user comes back). Also remembers that onboarding was hidden while Settings is open.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief): "No theme picker in onboarding. When onboarding ends, a small popup asks 'Change how Ghostex looks?'. Yes opens the floating theme editor Ghostex already has." and "After onboarding closes, open a short Live page that explains the Ghostex way of working: sessions and chat, coordinators and threads, the Inbox, Live pages." The question comes first; the page waits until it is answered and the theme editor (if Yes) is closed, so neither covers the other. Supersedes the look card of onboarding's Preferences step (2026-09-23 to 2026-11-25) and the theme editor queued after Add Project.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::Context;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::window::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
};

static LOOK_QUESTION_PENDING: AtomicBool = AtomicBool::new(false);
static WAY_PAGE_PENDING: AtomicBool = AtomicBool::new(false);
/// Onboarding's window is hidden, not closed, while Settings is open from it
/// (native_app_modal_lifecycle.rs); Settings closing shows it again.
static ONBOARDING_HIDDEN_FOR_SETTINGS: AtomicBool = AtomicBool::new(false);

const LOOK_QUESTION_ID: &str = "gpui-app-toast-onboarding-change-look";

/// Onboarding finished: ask about the look, then open the page.
pub(crate) fn queue_onboarding_wrap_up() {
    LOOK_QUESTION_PENDING.store(true, Ordering::Relaxed);
    WAY_PAGE_PENDING.store(true, Ordering::Relaxed);
}

pub(crate) fn note_onboarding_hidden_for_settings() {
    ONBOARDING_HIDDEN_FOR_SETTINGS.store(true, Ordering::Relaxed);
}

/// True once: the hidden onboarding window is due back.
pub(crate) fn take_onboarding_hidden_for_settings() -> bool {
    ONBOARDING_HIDDEN_FOR_SETTINGS.swap(false, Ordering::Relaxed)
}

/// Onboarding closed for good (finished, skipped or its window gone).
pub(crate) fn forget_onboarding_hidden_for_settings() {
    ONBOARDING_HIDDEN_FOR_SETTINGS.store(false, Ordering::Relaxed);
}

/// The window's native view, for `ghostex_capture::platform`'s hide and show.
fn native_view(
    window: gpui::WindowHandle<gpui_component::Root>,
    cx: &mut gpui::App,
) -> Option<usize> {
    window
        .update(cx, |_, window, _| {
            crate::app::helpers::cef_parent_native_view(window)
                .ok()
                .map(|native| native as usize)
        })
        .ok()
        .flatten()
}

impl GhostexGpuiApp {
    /// CDXC:Onboarding 2026-12-09 DECISION:
    /// User (onboarding v2 brief): "Going to Settings must not close onboarding. Onboarding stays open, or resumes where you were." Settings opening over onboarding (its More settings button, or any other way) hides onboarding's window, still running on the screen it was on, and Settings closing shows it again, as a hidden Live page comes back (app/visual_page_hidden.rs). Supersedes 2026-11-11's Add Project queued after Settings, which assumed setup ended there.
    pub(crate) fn hide_onboarding_for_settings(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self
            .native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == crate::app::model::GpuiAppModalKind::Onboarding)
            .map(|modal| modal.window)
        else {
            return;
        };
        if let Some(native) = native_view(window, cx) {
            crate::app::ghostex_capture::platform::detach_from_parent(native);
            crate::app::ghostex_capture::platform::hide_window(native);
            note_onboarding_hidden_for_settings();
        }
    }

    /// Settings closed: onboarding, hidden for it, comes back. False when there is none.
    pub(crate) fn show_onboarding_hidden_for_settings(&mut self, cx: &mut Context<Self>) -> bool {
        if !take_onboarding_hidden_for_settings() {
            return false;
        }
        let Some(window) = self
            .native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == crate::app::model::GpuiAppModalKind::Onboarding)
            .map(|modal| modal.window)
        else {
            return false;
        };
        let Some(native) = native_view(window, cx) else {
            return false;
        };
        let take_focus = crate::app::window_activation::may_take_keyboard(cx);
        // On macOS `show_window(native, false)` would order it over another app; attaching it
        // below orders it with the main window instead.
        if take_focus || !cfg!(target_os = "macos") {
            crate::app::ghostex_capture::platform::show_window(native, take_focus);
        }
        let main_window_native_view = self.parent_ns_view;
        let _ = window.update(cx, |_, window, _| {
            crate::app::window::attach_gpui_app_modal_window_to_main_window(
                window,
                main_window_native_view,
            );
        });
        true
    }

    /// Opens what onboarding left to show, one thing at a time.
    pub(crate) fn maybe_run_onboarding_wrap_up(&mut self, cx: &mut Context<Self>) {
        let look = LOOK_QUESTION_PENDING.load(Ordering::Relaxed);
        if !look && !WAY_PAGE_PENDING.load(Ordering::Relaxed) {
            return;
        }
        if self.has_open_app_modal()
            || !self.app_notices.queue.is_empty()
            || !crate::app::window_activation::may_take_keyboard(cx)
        {
            return;
        }
        if look {
            LOOK_QUESTION_PENDING.store(false, Ordering::Relaxed);
            self.upsert_gpui_app_toast(
                GpuiAppToast {
                    id: LOOK_QUESTION_ID.to_string(),
                    level: GpuiAppToastLevel::Info,
                    title: "Change how Ghostex looks?".to_string(),
                    description: Some("Pick a theme and watch the window change.".to_string()),
                    copy_text: None,
                    action: Some(GpuiAppToastAction::ChangeLook),
                    loading: false,
                    persistent: true,
                    duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                    epoch: 0,
                },
                cx,
            );
            return;
        }
        WAY_PAGE_PENDING.store(false, Ordering::Relaxed);
        self.open_ghostex_way_page(cx);
    }

    fn open_ghostex_way_page(&mut self, cx: &mut Context<Self>) {
        let request = cx.background_executor().spawn(async move {
            crate::app::helpers::gpui_gxserver_rpc_result(
                "/api/openGhostexWayPage",
                &json!({}),
                Duration::from_secs(10),
            )
        });
        cx.spawn(async move |this, cx| {
            // An older gxserver has no page: nothing opens.
            let Ok(value) = request.await else {
                return;
            };
            let url = value.get("url").and_then(Value::as_str).unwrap_or_default();
            if url.is_empty() {
                return;
            }
            let title = value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("How Ghostex works");
            let message = json!({
                "type": "open",
                "modal": "visualPage",
                "url": url,
                "title": title,
            });
            let _ = this.update(cx, |app, cx| app.open_gpui_visual_page_modal(&message, cx));
        })
        .detach();
    }
}
