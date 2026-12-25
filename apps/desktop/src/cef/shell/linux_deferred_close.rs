//! Two-phase Linux X11 teardown for windowed embedded Alloy CEF browsers.
//!
//! CDXC:CefRuntime 2026-12-25 WHY:
//! On Linux X11, each windowed CEF browser has a three-level window hierarchy:
//! `host` (Ghostex's 24-bit embed host) -> `cef_window` (`CefWindowX11`) -> `aura_xwindow`
//! (Chromium Aura's `DesktopWindowTreeHostPlatform` / `ui::X11Window`, which is the
//! `gfx::AcceleratedWidget` the GPU process draws to via GLX).
//!
//! When `CloseBrowser(true)` runs `CefWindowX11::Close()`, CEF sends `WM_DELETE_WINDOW` to
//! `cef_window` over X11 AND calls `DesktopWindowTreeHostPlatform::Close()`, which posts
//! `DesktopWindowTreeHostPlatform::CloseNow()` asynchronously to Chromium's UI task queue.
//! `CloseNow()` is what destroys `ui::Compositor` (a synchronous Mojo `DestroyCompositorFrameSink`
//! wait until the GPU process finishes destroying `SkiaOutputSurfaceImplOnGpu` / `WindowSurfaceGLX`)
//! before calling `XDestroyWindow(aura_xwindow)`.
//!
//! Under Ghostex's external message pump, `dispatch_pending_glib_main_context_sources()` delivers
//! `WM_DELETE_WINDOW` to `CefWindowX11::ProcessXEvent()` before the posted `CloseNow()` task runs,
//! and `CefWindowX11::ProcessXEvent()` immediately calls `XDestroyWindow(cef_window)` — recursively
//! destroying `aura_xwindow` in the X server while the GPU process still has in-flight
//! `InitializeForGL`, `Reshape`, or `SwapBuffers` tasks for it. ANGLE's `WindowSurfaceGLX::initialize`
//! then calls `XGetWindowAttributes` without checking for `BadWindow`, dereferences null
//! `attrs.visual->visualid` (or `libGLX_nvidia` segfaults in `WindowSurfaceGLX::swap`), crashing
//! the GPU process and freezing the main thread for 9–15 s inside `base::ConditionVariable::Wait`
//! (the synchronous compositor-teardown / GPU-channel wait while the crashed helper dumps core).
//!
//! Fix: close `aura_xwindow` first by sending `WM_DELETE_WINDOW` directly to it (which
//! `ui::X11Window::HandleEvent` routes to `DesktopWindowTreeHostPlatform::OnCloseRequest()` ->
//! `Widget::Close()` -> `CloseNow()` -> `[Sync] DestroyCompositorFrameSink` ->
//! `XDestroyWindow(aura_xwindow)`), keep `cef_window` and `host` alive while holding `DoClose`,
//! and only call `host.close_browser(1)` once `DestroyNotify` confirms `aura_xwindow` is gone.

#[cfg(target_os = "linux")]
mod imp {
    use super::super::*;
    use cef::post_delayed_task;

    /// Upper bound for waiting on `DesktopWindowTreeHostPlatform::CloseNow()` to destroy Aura's
    /// child X11 window before proceeding with `close_browser(1)`, so a wedged close can never
    /// hold a `CefBrowser` reference indefinitely.
    const FALLBACK_AURA_CLOSE_DELAY_MS: i64 = 3_000;
    /// Upper bound for keeping the active 30 Hz pump cap while phase 2 waits for CEF's
    /// `on_before_close` after `close_browser(1)` has already been issued.
    const HOST_CLOSE_PUMP_HOLD_MS: i64 = 2_000;
    /// Maximum time `flush_linux_deferred_closes()` pumps CEF + glib during app shutdown to let
    /// in-flight `CloseNow()` and `on_before_close` teardowns finish cleanly before
    /// `cef::shutdown()`.
    const SHUTDOWN_FLUSH_BUDGET: std::time::Duration = std::time::Duration::from_millis(500);

    struct PendingLinuxBrowserClose {
        browser: cef::Browser,
        _client: Option<cef::Client>,
        _request_context: cef::RequestContext,
        native_view: *mut c_void,
        remaining_children: HashSet<u32>,
    }

    thread_local! {
        /// Phase 1: browsers waiting for Chromium Aura's `CloseNow()` to finish destroying their
        /// child `ui::X11Window` (`aura_xwindow`) before `CefWindowX11::Close()` runs.
        static PENDING_AURA_CLOSES: RefCell<HashMap<c_int, PendingLinuxBrowserClose>> =
            RefCell::new(HashMap::new());
        /// Phase 2: browsers for which `close_browser(1)` has been issued after Aura teardown and
        /// that are waiting for `CefWindowX11::ProcessXEvent(WM_DELETE_WINDOW)` -> `on_before_close`.
        static PENDING_HOST_CLOSES: RefCell<HashSet<c_int>> = RefCell::new(HashSet::new());
    }

    /// Cross-thread count of phase-1 + phase-2 pending Linux windowed closes so
    /// `linux_x11::pump_max_timer_delay_ms()` stays at 30 Hz until X11 teardown completes.
    static PENDING_CLOSE_COUNT: AtomicUsize = AtomicUsize::new(0);

    fn sync_pending_close_count() {
        let count = PENDING_AURA_CLOSES.with(|pending| pending.borrow().len())
            + PENDING_HOST_CLOSES.with(|pending| pending.borrow().len());
        PENDING_CLOSE_COUNT.store(count, Ordering::Release);
    }

    wrap_task! {
        struct GhostexFinishDeferredLinuxCloseTask {
            browser_id: c_int,
            reason: &'static str,
        }

        impl Task {
            fn execute(&self) {
                finish_aura_close(self.browser_id, self.reason);
            }
        }
    }

    wrap_task! {
        struct GhostexExpireLinuxHostCloseHoldTask {
            browser_id: c_int,
        }

        impl Task {
            fn execute(&self) {
                if PENDING_HOST_CLOSES.with(|pending| pending.borrow_mut().remove(&self.browser_id))
                {
                    sync_pending_close_count();
                }
            }
        }
    }

    fn complete_close_now(
        browser: cef::Browser,
        _client: Option<cef::Client>,
        _request_context: cef::RequestContext,
        track_host_close: bool,
    ) {
        let Some(host) = browser.host() else {
            return;
        };
        let browser_id = browser.identifier();
        if track_host_close {
            let shutting_down = CEF_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire);
            let should_track = if shutting_down {
                true
            } else {
                let mut expire = GhostexExpireLinuxHostCloseHoldTask::new(browser_id);
                post_delayed_task(ThreadId::UI, Some(&mut expire), HOST_CLOSE_PUMP_HOLD_MS) != 0
            };
            if should_track {
                PENDING_HOST_CLOSES.with(|pending| pending.borrow_mut().insert(browser_id));
                sync_pending_close_count();
            }
        }
        host.close_browser(1);
        platform::schedule_message_pump_work(0);
    }

    fn finish_aura_close(browser_id: c_int, reason: &'static str) {
        let pending = PENDING_AURA_CLOSES.with(|pending| pending.borrow_mut().remove(&browser_id));
        let Some(pending) = pending else {
            return;
        };
        platform::forget_watched_closing_children(browser_id);
        sync_pending_close_count();
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::HostLifecycle,
            "gpui.cef.linuxDeferredCloseFinished",
            serde_json::json!({
                "browserId": browser_id,
                "reason": reason,
                "remainingChildren": pending.remaining_children.len(),
            }),
        );
        complete_close_now(
            pending.browser,
            pending._client,
            pending._request_context,
            true,
        );
    }

    /// Starts two-phase Linux X11 close for a windowed `CefBrowser` whose `app_initiated_close`
    /// flag is already set and whose embed host has already been unmapped and unregistered.
    pub(crate) fn begin_linux_deferred_close(
        browser: cef::Browser,
        client: Option<cef::Client>,
        request_context: cef::RequestContext,
        native_view: *mut c_void,
    ) {
        if CEF_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire) || !context_initialized() {
            complete_close_now(browser, client, request_context, false);
            return;
        }
        if let Some(host) = browser.host() {
            host.set_audio_muted(1);
            if host.has_dev_tools() != 0 {
                host.close_dev_tools();
            }
        }
        browser.stop_load();

        let browser_id = browser.identifier();
        let children = platform::request_aura_child_close(browser_id, native_view);
        if children.is_empty() {
            complete_close_now(browser, client, request_context, true);
            return;
        }

        let replaced = PENDING_AURA_CLOSES.with(|pending| {
            pending.borrow_mut().insert(
                browser_id,
                PendingLinuxBrowserClose {
                    browser,
                    _client: client,
                    _request_context: request_context,
                    native_view,
                    remaining_children: children.into_iter().collect(),
                },
            )
        });
        sync_pending_close_count();
        if let Some(previous) = replaced {
            complete_close_now(
                previous.browser,
                previous._client,
                previous._request_context,
                true,
            );
        }

        let mut fallback = GhostexFinishDeferredLinuxCloseTask::new(browser_id, "fallbackTimeout");
        if post_delayed_task(
            ThreadId::UI,
            Some(&mut fallback),
            FALLBACK_AURA_CLOSE_DELAY_MS,
        ) == 0
        {
            finish_aura_close(browser_id, "postTaskFailed");
            return;
        }
        platform::schedule_message_pump_work(0);
    }

    /// Called on the main thread when X11 delivers `DestroyNotify` for a watched Aura child
    /// window, meaning `DesktopWindowTreeHostPlatform::CloseNow()` has finished its synchronous
    /// compositor teardown and destroyed the window.
    pub(crate) fn note_linux_aura_child_destroyed(browser_id: c_int, child: u32) {
        let ready = PENDING_AURA_CLOSES.with(|pending| {
            let mut pending = pending.borrow_mut();
            let Some(entry) = pending.get_mut(&browser_id) else {
                return false;
            };
            entry.remaining_children.remove(&child);
            entry.remaining_children.is_empty()
        });
        if ready {
            finish_aura_close(browser_id, "auraDestroyed");
        }
    }

    /// True while `browser_id` is in phase 1 (waiting for Aura's child window to finish closing),
    /// so `LifeSpanHandler::do_close` holds any duplicate close request instead of letting
    /// `CefWindowX11::Close()` destroy the parent window prematurely.
    pub(crate) fn is_linux_deferred_close_pending(browser_id: Option<c_int>) -> bool {
        let Some(browser_id) = browser_id else {
            return false;
        };
        PENDING_AURA_CLOSES.with(|pending| pending.borrow().contains_key(&browser_id))
    }

    /// True while any Linux windowed close is in phase 1 or phase 2 so the external pump stays
    /// responsive enough to drain X11 events (`WM_DELETE_WINDOW`, `CloseNow`, `on_before_close`).
    pub(crate) fn has_pending_linux_deferred_closes() -> bool {
        PENDING_CLOSE_COUNT.load(Ordering::Acquire) > 0
    }

    /// Clears deferred-close bookkeeping once `on_before_close` runs for `browser_id`.
    pub(crate) fn forget_linux_deferred_close(browser_id: c_int) {
        let removed_aura =
            PENDING_AURA_CLOSES.with(|pending| pending.borrow_mut().remove(&browser_id));
        let removed_host =
            PENDING_HOST_CLOSES.with(|pending| pending.borrow_mut().remove(&browser_id));
        if removed_aura.is_some() {
            platform::forget_watched_closing_children(browser_id);
        }
        if removed_aura.is_some() || removed_host {
            sync_pending_close_count();
        }
        // Drop CEF handles only after all `RefCell` borrows are released and counts are synced so
        // any re-entrant CEF destructor callback cannot hit a `BorrowMutError`.
        drop(removed_aura);
    }

    /// Completes any pending Linux deferred closes cleanly before `cef::shutdown()`. GPUI's event
    /// loop has already stopped when `shutdown()` runs, so pump CEF + glib briefly while checking
    /// whether each browser's Aura child window has finished closing before issuing
    /// `close_browser(1)` and releasing every `CefBrowser` reference.
    pub(crate) fn flush_linux_deferred_closes() {
        let deadline = std::time::Instant::now() + SHUTDOWN_FLUSH_BUDGET;
        loop {
            let ready_ids: Vec<c_int> = PENDING_AURA_CLOSES.with(|pending| {
                pending
                    .borrow()
                    .iter()
                    .filter_map(|(&browser_id, entry)| {
                        (!platform::has_live_aura_children(entry.native_view)).then_some(browser_id)
                    })
                    .collect()
            });
            for browser_id in ready_ids {
                finish_aura_close(browser_id, "shutdownAuraDestroyed");
            }
            let still_waiting_aura =
                PENDING_AURA_CLOSES.with(|pending| !pending.borrow().is_empty());
            let still_waiting_host =
                PENDING_HOST_CLOSES.with(|pending| !pending.borrow().is_empty());
            if (!still_waiting_aura && !still_waiting_host) || std::time::Instant::now() >= deadline
            {
                break;
            }
            platform::pump_once_for_shutdown();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let drained: Vec<(c_int, PendingLinuxBrowserClose)> =
            PENDING_AURA_CLOSES.with(|pending| pending.borrow_mut().drain().collect());
        for (browser_id, pending) in drained {
            platform::forget_watched_closing_children(browser_id);
            complete_close_now(
                pending.browser,
                pending._client,
                pending._request_context,
                false,
            );
        }
        PENDING_HOST_CLOSES.with(|pending| pending.borrow_mut().clear());
        sync_pending_close_count();
        for _ in 0..8 {
            platform::pump_once_for_shutdown();
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use imp::{
    begin_linux_deferred_close, flush_linux_deferred_closes, forget_linux_deferred_close,
    has_pending_linux_deferred_closes, is_linux_deferred_close_pending,
    note_linux_aura_child_destroyed,
};

#[cfg(not(target_os = "linux"))]
pub(crate) fn flush_linux_deferred_closes() {}
