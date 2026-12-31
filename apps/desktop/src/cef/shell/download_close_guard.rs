//! Keeps a closing browser's `WebContents` alive while CEF's `ChooseDownloadPath` is in flight.
//!
//! CDXC:Browser 2026-12-30 WHY:
//! After `BeforeDownloadCallback::cont(path, 1)` returns, CEF 158 runs `GenerateFilename` on a
//! thread pool and posts `CefBeforeDownloadCallbackImpl::ChooseDownloadPath` back to the UI
//! thread. When `show_dialog` is true and the download is still `IN_PROGRESS`, `ChooseDownloadPath`
//! calls `content::DownloadItemUtils::GetWebContents(download_item)` and passes the result straight
//! to `CefBrowserHostBase::GetBrowserForContents(web_contents)` without checking for null
//! (`libcef.so` `ChooseDownloadPath` + `GetBrowserForContents` -> `SupportsUserData::GetUserData`,
//! SIGSEGV). If the tab closed in that window, `GetWebContents` is null and the whole app crashes
//! (proven in the crash dump and in Build 9's `libcef.so`, so released versions share the bug).
//!
//! Fix: track each download whose `cont(..., 1)` is waiting for `ChooseDownloadPath` to reach
//! `DialogHandler::on_file_dialog(SAVE)`. If `CefBrowser::drop` runs while any are in flight, hide
//! the view right away and defer the native close until `on_file_dialog(SAVE)` cancels the prompt
//! (or `on_download_updated` reports the download is no longer in progress, or a short fallback
//! timer / shutdown fires). Once the user's Save dialog has opened, the download is no longer
//! tracked here, so closing a tab while an accepted file saves to disk stays unaffected.

use super::*;
use cef::post_delayed_task;
use std::collections::VecDeque;

/// Upper bound for waiting on `GenerateFilename` -> `ChooseDownloadPath` so a closed browser can
/// never stay held if CEF drops a download without invoking `on_file_dialog` or
/// `on_download_updated`.
const FALLBACK_DOWNLOAD_CLOSE_DELAY_MS: i64 = 2_000;

struct DownloadCloseState<F> {
    /// Downloads per `browser_id` that called `BeforeDownloadCallback::cont(_, 1)` and have not
    /// yet reached `ChooseDownloadPath` -> `on_file_dialog(SAVE)`.
    pending: HashMap<i32, VecDeque<u32>>,
    /// Deferred browser teardowns waiting for their in-flight `ChooseDownloadPath` calls to pass.
    deferred: HashMap<i32, F>,
}

impl<F> Default for DownloadCloseState<F> {
    fn default() -> Self {
        Self {
            pending: HashMap::new(),
            deferred: HashMap::new(),
        }
    }
}

/// Outcome of an event on `DownloadCloseState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DialogReached {
    /// The browser is already closing: cancel the Save dialog instead of showing it.
    cancel_dialog: bool,
    /// No more in-flight `ChooseDownloadPath` calls remain for this closing browser: run its
    /// deferred close on the next UI turn.
    ready_to_close: bool,
}

/// Outcome of `on_download_updated` on `DownloadCloseState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DownloadUpdated {
    /// Cancel this in-progress download whose Save dialog has not opened yet on a closing browser.
    cancel_download: bool,
    /// All in-flight `ChooseDownloadPath` calls for this closing browser are gone: run its
    /// deferred close on the next UI turn.
    ready_to_close: bool,
}

impl<F> DownloadCloseState<F> {
    fn dialog_started(&mut self, browser_id: i32, download_id: u32) {
        self.pending
            .entry(browser_id)
            .or_default()
            .push_back(download_id);
    }

    fn has_pending(&self, browser_id: i32) -> bool {
        self.pending
            .get(&browser_id)
            .is_some_and(|queue| !queue.is_empty())
    }

    fn is_closing(&self, browser_id: i32) -> bool {
        self.deferred.contains_key(&browser_id)
    }

    fn dialog_reached(&mut self, browser_id: i32) -> DialogReached {
        if let Some(queue) = self.pending.get_mut(&browser_id) {
            queue.pop_front();
            if queue.is_empty() {
                self.pending.remove(&browser_id);
            }
        }
        let closing = self.deferred.contains_key(&browser_id);
        DialogReached {
            cancel_dialog: closing,
            ready_to_close: closing && !self.has_pending(browser_id),
        }
    }

    fn download_updated(
        &mut self,
        browser_id: i32,
        download_id: u32,
        in_progress: bool,
    ) -> DownloadUpdated {
        let closing = self.deferred.contains_key(&browser_id);
        if in_progress {
            let still_pending = self
                .pending
                .get(&browser_id)
                .is_some_and(|queue| queue.contains(&download_id));
            return DownloadUpdated {
                cancel_download: closing && still_pending,
                ready_to_close: false,
            };
        }
        if let Some(queue) = self.pending.get_mut(&browser_id) {
            if let Some(index) = queue.iter().position(|id| *id == download_id) {
                queue.remove(index);
            }
            if queue.is_empty() {
                self.pending.remove(&browser_id);
            }
        }
        DownloadUpdated {
            cancel_download: false,
            ready_to_close: closing && !self.has_pending(browser_id),
        }
    }

    fn defer_close(&mut self, browser_id: i32, finish: F) -> Result<(), F> {
        if !self.has_pending(browser_id) {
            return Err(finish);
        }
        self.deferred.insert(browser_id, finish);
        Ok(())
    }

    fn take_deferred(&mut self, browser_id: i32) -> Option<F> {
        self.pending.remove(&browser_id);
        self.deferred.remove(&browser_id)
    }

    fn forget(&mut self, browser_id: i32) {
        self.pending.remove(&browser_id);
        self.deferred.remove(&browser_id);
    }

    fn drain_all(&mut self) -> Vec<F> {
        self.pending.clear();
        self.deferred.drain().map(|(_, finish)| finish).collect()
    }

    fn deferred_count(&self) -> usize {
        self.deferred.len()
    }
}

type DeferredCloseFn = Box<dyn FnOnce()>;

thread_local! {
    static STATE: RefCell<DownloadCloseState<DeferredCloseFn>> =
        RefCell::new(DownloadCloseState::default());
}

/// Cross-thread count of browsers waiting on an in-flight `ChooseDownloadPath` before closing, so
/// the Windows and Linux external CEF pumps stay active until teardown finishes.
static DEFERRED_DOWNLOAD_CLOSE_COUNT: AtomicUsize = AtomicUsize::new(0);

fn sync_deferred_count(state: &DownloadCloseState<DeferredCloseFn>) {
    DEFERRED_DOWNLOAD_CLOSE_COUNT.store(state.deferred_count(), Ordering::Release);
}

wrap_task! {
    struct GhostexFinishDownloadCloseTask {
        browser_id: c_int,
    }

    impl Task {
        fn execute(&self) {
            finish_deferred_download_close(self.browser_id);
        }
    }
}

fn finish_deferred_download_close(browser_id: i32) {
    let finish = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let finish = state.take_deferred(browser_id);
        sync_deferred_count(&state);
        finish
    });
    if let Some(finish) = finish {
        finish();
    }
}

fn schedule_deferred_download_close(browser_id: i32) {
    let mut task = GhostexFinishDownloadCloseTask::new(browser_id);
    post_task(ThreadId::UI, Some(&mut task));
    platform::schedule_message_pump_work(0);
}

/// Records that `browser_id` called `BeforeDownloadCallback::cont(_, 1)` for `download_id` and is
/// now waiting for CEF's `GenerateFilename` -> `ChooseDownloadPath` round-trip.
pub(crate) fn note_download_dialog_started(browser_id: i32, download_id: u32) {
    STATE.with(|state| state.borrow_mut().dialog_started(browser_id, download_id));
}

/// `ChooseDownloadPath` reached `DialogHandler::on_file_dialog(SAVE)` for `browser_id`. Returns
/// `true` when the browser is already closing and the caller must cancel the Save dialog.
pub(crate) fn note_download_dialog_reached(browser_id: i32) -> bool {
    let outcome = STATE.with(|state| state.borrow_mut().dialog_reached(browser_id));
    if outcome.ready_to_close {
        schedule_deferred_download_close(browser_id);
    }
    outcome.cancel_dialog
}

/// `DownloadHandler::on_download_updated` fired for `download_id` on `browser_id`. Returns `true`
/// when the browser is closing and this un-prompted download should be cancelled.
pub(crate) fn note_download_updated(browser_id: i32, download_id: u32, in_progress: bool) -> bool {
    let outcome = STATE.with(|state| {
        state
            .borrow_mut()
            .download_updated(browser_id, download_id, in_progress)
    });
    if outcome.ready_to_close {
        schedule_deferred_download_close(browser_id);
    }
    outcome.cancel_download
}

/// Whether `browser_id` is currently holding off its teardown until `ChooseDownloadPath` finishes.
pub(crate) fn browser_is_closing_for_download(browser_id: i32) -> bool {
    STATE.with(|state| state.borrow().is_closing(browser_id))
}

/// Whether `browser_id` has an in-flight `ChooseDownloadPath` call that still needs `WebContents`.
pub(crate) fn browser_has_pending_download_dialog(browser_id: i32) -> bool {
    !CEF_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire)
        && STATE.with(|state| state.borrow().has_pending(browser_id))
}

/// Holds `finish` until `browser_id`'s in-flight `ChooseDownloadPath` calls pass, or runs it
/// immediately if none are pending (or shutdown is under way).
pub(crate) fn defer_close_for_pending_download(browser_id: i32, finish: DeferredCloseFn) {
    if CEF_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire) || !context_initialized() {
        finish();
        return;
    }
    let immediate = STATE.with(|state| {
        let mut state = state.borrow_mut();
        match state.defer_close(browser_id, finish) {
            Ok(()) => {
                sync_deferred_count(&state);
                None
            }
            Err(finish) => Some(finish),
        }
    });
    if let Some(finish) = immediate {
        finish();
        return;
    }
    let mut fallback = GhostexFinishDownloadCloseTask::new(browser_id);
    post_delayed_task(
        ThreadId::UI,
        Some(&mut fallback),
        FALLBACK_DOWNLOAD_CLOSE_DELAY_MS,
    );
    platform::schedule_message_pump_work(0);
}

/// Clears bookkeeping when `on_before_close` finishes tearing down `browser_id`.
pub(crate) fn forget_download_close_guard(browser_id: i32) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.forget(browser_id);
        sync_deferred_count(&state);
    });
}

/// Runs all deferred download closes before `cef::shutdown()`.
pub(crate) fn flush_pending_download_closes() {
    let pending = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let pending = state.drain_all();
        sync_deferred_count(&state);
        pending
    });
    for finish in pending {
        finish();
    }
}

/// Whether any browser is waiting on an in-flight `ChooseDownloadPath` before closing.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn has_pending_download_closes() -> bool {
    DEFERRED_DOWNLOAD_CLOSE_COUNT.load(Ordering::Acquire) > 0
}

#[cfg(test)]
mod download_close_guard_tests {
    use super::*;

    #[test]
    fn closing_while_choose_download_path_is_in_flight_defers_and_cancels_dialog() {
        let mut state = DownloadCloseState::<&'static str>::default();
        state.dialog_started(7, 101);
        assert!(state.has_pending(7));
        assert!(state.defer_close(7, "close-7").is_ok());
        assert!(state.is_closing(7));

        let reached = state.dialog_reached(7);
        assert_eq!(
            reached,
            DialogReached {
                cancel_dialog: true,
                ready_to_close: true,
            }
        );
        assert_eq!(state.take_deferred(7), Some("close-7"));
        assert!(!state.is_closing(7));
        assert!(!state.has_pending(7));
    }

    #[test]
    fn closing_after_save_dialog_opened_does_not_defer_or_cancel_active_download() {
        let mut state = DownloadCloseState::<&'static str>::default();
        state.dialog_started(7, 101);
        assert_eq!(
            state.dialog_reached(7),
            DialogReached {
                cancel_dialog: false,
                ready_to_close: false,
            }
        );
        // Save dialog already opened; closing the tab runs immediately and leaves the download alone.
        assert_eq!(state.defer_close(7, "close-7"), Err("close-7"));
        assert_eq!(
            state.download_updated(7, 101, true),
            DownloadUpdated {
                cancel_download: false,
                ready_to_close: false,
            }
        );
    }

    #[test]
    fn closing_waits_for_all_in_flight_downloads_and_cancels_unprompted_ones() {
        let mut state = DownloadCloseState::<&'static str>::default();
        state.dialog_started(9, 201);
        state.dialog_started(9, 202);
        assert!(state.defer_close(9, "close-9").is_ok());

        // An update for an un-prompted in-progress download on a closing tab cancels it.
        assert_eq!(
            state.download_updated(9, 201, true),
            DownloadUpdated {
                cancel_download: true,
                ready_to_close: false,
            }
        );
        // Once it stops being in progress, 202 is still pending so close waits.
        assert_eq!(
            state.download_updated(9, 201, false),
            DownloadUpdated {
                cancel_download: false,
                ready_to_close: false,
            }
        );
        // When 202 reaches on_file_dialog, it is cancelled and the tab can finally close.
        assert_eq!(
            state.dialog_reached(9),
            DialogReached {
                cancel_dialog: true,
                ready_to_close: true,
            }
        );
        assert_eq!(state.take_deferred(9), Some("close-9"));
    }

    #[test]
    fn flush_drains_all_deferred_closes() {
        let mut state = DownloadCloseState::<i32>::default();
        state.dialog_started(1, 10);
        state.dialog_started(2, 20);
        assert!(state.defer_close(1, 1).is_ok());
        assert!(state.defer_close(2, 2).is_ok());
        let mut drained = state.drain_all();
        drained.sort();
        assert_eq!(drained, vec![1, 2]);
        assert_eq!(state.deferred_count(), 0);
        assert!(!state.has_pending(1));
        assert!(!state.has_pending(2));
    }
}
