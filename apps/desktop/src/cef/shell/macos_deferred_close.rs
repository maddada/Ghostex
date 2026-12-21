//! Deferred macOS teardown for embedded Alloy CEF browsers (GitHub #1357).
//!
//! CDXC:CefRuntime 2026-12-07 WHY:
//! In prebuilt CEF 158 (`libcef/browser/alloy/dialogs/alloy_web_contents_dialog_helper.cc`),
//! `AlloyWebContentsDialogHelper` implements `web_modal::WebContentsModalDialogHost` with an
//! `observer_list_`, but defines no destructor and never notifies `observer.OnHostDestroying()`.
//! When an embedded Alloy browser is destroyed while any Chromium `ConstrainedWindowWidget` is
//! open (or still finishing its async close), `AlloyBrowserHostImpl::DestroyBrowser()` calls
//! `owned_web_contents_.reset()` (which queues an async `-[NativeWidgetMacNSWindow close]` or
//! runs `ConstrainedWindowAnimationHide`), then immediately frees `platform_delegate_` (and thus
//! `AlloyWebContentsDialogHelper`) synchronously. When the queued `-[NativeWidgetMacNSWindow
//! close]` runs on a later UI loop turn, `ModalDialogHostObserverViews::~ModalDialogHostObserverViews()`
//! calls `ScopedObservation::Reset()` -> `host_->RemoveObserver(this)` on the freed helper
//! (`EXC_BAD_ACCESS` at PartitionAlloc's `0xef` zap + vtable offset `0x40`).
//!
//! Workaround on macOS: every Ghostex embedded browser closes through `CefBrowser::drop`. Instead
//! of releasing `CefBrowserHostView` (which triggers `dealloc` -> `WindowDestroyed()`) right away,
//! hide and detach the view while keeping the retained reference alive, mute audio, and navigate
//! the main frame to a cross-host blank document (`about:blank`, or `data:text/html,` if already
//! `about:blank`). Chromium's `WebContentsModalDialogManager::DidFinishNavigation` then calls
//! `CloseAllDialogs()` while `AlloyWebContentsDialogHelper` is still alive. After `on_load_end`
//! for that navigation plus `POST_NAVIGATE_CLOSE_DELAY_MS` (clearing both the posted close task
//! and Chromium's 180 ms `ConstrainedWindowAnimationHide`), or after `FALLBACK_CLOSE_DELAY_MS` if
//! the renderer cannot commit, we release the retained view and call `close_browser(1)`.

use super::*;

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use cef::post_delayed_task;

    /// Wait after the cross-host blank navigation commits so both an immediate posted
    /// `-[NativeWidgetMacNSWindow close]` and Chromium's 180 ms `ConstrainedWindowAnimationHide`
    /// (`ui/base/cocoa/constrained_window/constrained_window_animation.mm`) finish destroying any
    /// `ConstrainedWindowWidget` while `AlloyWebContentsDialogHelper` is still alive.
    const POST_NAVIGATE_CLOSE_DELAY_MS: i64 = 250;
    /// Upper bound if a crashed or hung renderer never commits the blank navigation, so a closed
    /// browser can never stay held indefinitely.
    const FALLBACK_CLOSE_DELAY_MS: i64 = 1_000;

    struct PendingMacosBrowserClose {
        browser: cef::Browser,
        _client: Option<cef::Client>,
        _request_context: cef::RequestContext,
        retained_native_view: *mut c_void,
        target_url: &'static str,
        navigated: bool,
    }

    thread_local! {
        static PENDING_MACOS_DEFERRED_CLOSES: RefCell<HashMap<c_int, PendingMacosBrowserClose>> =
            RefCell::new(HashMap::new());
    }

    wrap_task! {
        struct GhostexFinishDeferredMacosCloseTask {
            browser_id: c_int,
            reason: &'static str,
        }

        impl Task {
            fn execute(&self) {
                finish_deferred_close(self.browser_id, self.reason);
            }
        }
    }

    fn complete_close_now(
        browser: cef::Browser,
        _client: Option<cef::Client>,
        _request_context: cef::RequestContext,
        retained_native_view: *mut c_void,
    ) {
        if !retained_native_view.is_null() {
            platform::release_native_view(retained_native_view);
        }
        if let Some(host) = browser.host() {
            host.close_browser(1);
            platform::schedule_message_pump_work(0);
        }
    }

    fn finish_deferred_close(browser_id: c_int, reason: &'static str) {
        let pending =
            PENDING_MACOS_DEFERRED_CLOSES.with(|pending| pending.borrow_mut().remove(&browser_id));
        let Some(pending) = pending else {
            return;
        };
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.cef.deferredCloseFinished",
            serde_json::json!({
                "browserId": browser_id,
                "reason": reason,
                "navigated": pending.navigated,
            }),
        );
        complete_close_now(
            pending.browser,
            pending._client,
            pending._request_context,
            pending.retained_native_view,
        );
    }

    /// Starts the deferred macOS close for a `CefBrowser` whose `app_initiated_close` flag is
    /// already set and whose native view has already been unregistered from Ghostex's registries.
    pub(crate) fn begin_macos_deferred_close(
        browser: cef::Browser,
        client: Option<cef::Client>,
        request_context: cef::RequestContext,
        retained_native_view: *mut c_void,
    ) {
        if CEF_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire) || !context_initialized() {
            complete_close_now(browser, client, request_context, retained_native_view);
            return;
        }
        if !retained_native_view.is_null() {
            platform::detach_native_view_without_release(retained_native_view);
        }
        if let Some(host) = browser.host() {
            host.set_audio_muted(1);
            if host.has_dev_tools() != 0 {
                host.close_dev_tools();
            }
        }
        let browser_id = browser.identifier();
        let main_frame = browser.main_frame();
        let current_url = main_frame
            .as_ref()
            .map(|frame| CefString::from(&frame.url()).to_string())
            .unwrap_or_default();
        // `WebContentsModalDialogManager::DidFinishNavigation` calls `CloseAllDialogs()` whenever
        // `SameDomainOrHost(previous_url, next_url)` is false on a committed primary main-frame
        // navigation. Switching between `about:blank` and `data:text/html,` guarantees a
        // cross-document navigation with an empty host even if the browser was already on
        // `about:blank`.
        let target_url: &'static str = if current_url.eq_ignore_ascii_case("about:blank") {
            "data:text/html,"
        } else {
            "about:blank"
        };
        let navigated = main_frame.is_none();
        let delay_ms = if navigated {
            // No live main frame to navigate; still wait one close-animation window so any
            // already-closing constrained widget finishes before `AlloyWebContentsDialogHelper`
            // is freed.
            POST_NAVIGATE_CLOSE_DELAY_MS
        } else {
            browser.stop_load();
            FALLBACK_CLOSE_DELAY_MS
        };
        let replaced = PENDING_MACOS_DEFERRED_CLOSES.with(|pending| {
            pending.borrow_mut().insert(
                browser_id,
                PendingMacosBrowserClose {
                    browser,
                    _client: client,
                    _request_context: request_context,
                    retained_native_view,
                    target_url,
                    navigated,
                },
            )
        });
        if let Some(previous) = replaced {
            complete_close_now(
                previous.browser,
                previous._client,
                previous._request_context,
                previous.retained_native_view,
            );
        }
        if let Some(main_frame) = main_frame {
            main_frame.load_url(Some(&CefString::from(target_url)));
        }
        let reason = if navigated {
            "noMainFrame"
        } else {
            "fallbackTimeout"
        };
        let mut task = GhostexFinishDeferredMacosCloseTask::new(browser_id, reason);
        if post_delayed_task(ThreadId::UI, Some(&mut task), delay_ms) == 0 {
            finish_deferred_close(browser_id, "postTaskFailed");
            return;
        }
        platform::schedule_message_pump_work(0);
    }

    /// Called from main-frame `LoadHandler::on_load_end` once `app_initiated_close` is set.
    /// When the closing blank navigation commits, schedule final teardown after the close
    /// animation window so we do not wait for the longer fallback timeout.
    pub(crate) fn note_macos_deferred_close_navigated(browser_id: c_int, frame_url: &str) {
        let should_schedule = PENDING_MACOS_DEFERRED_CLOSES.with(|pending| {
            let mut pending = pending.borrow_mut();
            let Some(entry) = pending.get_mut(&browser_id) else {
                return false;
            };
            if entry.navigated || !frame_url.eq_ignore_ascii_case(entry.target_url) {
                return false;
            }
            entry.navigated = true;
            true
        });
        if !should_schedule {
            return;
        }
        let mut task = GhostexFinishDeferredMacosCloseTask::new(browser_id, "afterNavigate");
        if post_delayed_task(ThreadId::UI, Some(&mut task), POST_NAVIGATE_CLOSE_DELAY_MS) == 0 {
            finish_deferred_close(browser_id, "postTaskFailed");
        }
    }

    /// Completes any still-pending deferred closes immediately before `cef::shutdown()` so no
    /// `CefBrowser` reference outlives CEF teardown.
    pub(crate) fn flush_macos_deferred_closes() {
        let drained: Vec<(c_int, PendingMacosBrowserClose)> =
            PENDING_MACOS_DEFERRED_CLOSES.with(|pending| pending.borrow_mut().drain().collect());
        for (_, pending) in drained {
            complete_close_now(
                pending.browser,
                pending._client,
                pending._request_context,
                pending.retained_native_view,
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) use imp::{
    begin_macos_deferred_close, flush_macos_deferred_closes, note_macos_deferred_close_navigated,
};

#[cfg(not(target_os = "macos"))]
pub(crate) fn note_macos_deferred_close_navigated(_browser_id: c_int, _frame_url: &str) {}

#[cfg(not(target_os = "macos"))]
pub(crate) fn flush_macos_deferred_closes() {}
