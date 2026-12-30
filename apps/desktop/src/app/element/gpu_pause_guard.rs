//! Protects unsaved typed text in a windowless `CefSurface` when repeated GPU helper crashes pause
//! windowless web pages for the rest of this run.
//!
//! CDXC:Browser 2026-12-30 WHY:
//! At the third GPU helper crash, pages without unsaved text pause immediately so Chromium stops
//! respawning the crashing GPU helper. A page that reports unsaved typed text (`page_keep_awake`,
//! or typing inside a cross-origin iframe via `typed_in_frame`), or has not answered yet, stays
//! open as long as it still draws, so the user never loses what they typed without being asked.
//! It pauses once it confirms no unsaved text (`Some(false)`), stays silent while visible and
//! asking for frames, fails to answer while hidden, or the GPU helper crashes again.

use std::time::{Duration, Instant};

use gpui::Context;

use super::CefSurface;

/// Fast initial poll while waiting for `ask_page_keep_awake()`'s DevTools answer so clean pages
/// pause within ~50 ms of the third GPU crash.
const GPU_PAUSE_ANSWER_POLL: Duration = Duration::from_millis(50);
const GPU_PAUSE_FAST_POLLS: u32 = 10;
/// Steady poll cadence while a protected page stays open.
const GPU_PAUSE_STEADY_POLL: Duration = Duration::from_millis(500);
/// How long a visible kept-open page may stay silent without painting a valid frame under the
/// post-crash GPU process before being paused.
const GPU_PAUSE_SILENT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a hidden page that never answers `ask_page_keep_awake()` waits before being paused
/// (matches `PAGE_KEEP_AWAKE_QUESTION_TIMEOUT` for a hung renderer).
const HIDDEN_UNANSWERED_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GpuPauseGuardMode {
    /// Waiting for a fresh `page_keep_awake` answer from the page.
    WaitingAnswer,
    /// Page confirmed unsaved text (or cross-origin iframe typing): never closed while it still
    /// draws, even if the user momentarily clears the field while editing; paused only if it stays
    /// silent or the GPU helper crashes again.
    ProtectedUnsaved,
}

#[derive(Clone, Copy, Debug)]
struct GpuPauseGuardInput {
    current_gpu_start: u32,
    typed_in_frame: bool,
    keep_awake_answer: Option<bool>,
    visible: bool,
    could_draw: bool,
    drew_after_pause: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GpuPauseGuardDecision {
    Pause,
    KeepOpen {
        ask_keep_awake: bool,
        ask_draw_again: bool,
    },
}

struct GpuPauseGuard {
    paused_at_gpu_start: u32,
    started_at: Instant,
    mode: GpuPauseGuardMode,
    asked_draw_again: bool,
    silent_since: Option<Instant>,
    hidden_unanswered_since: Option<Instant>,
}

impl GpuPauseGuard {
    fn new(paused_at_gpu_start: u32, started_at: Instant, typed_in_frame: bool) -> Self {
        Self {
            paused_at_gpu_start,
            started_at,
            mode: if typed_in_frame {
                GpuPauseGuardMode::ProtectedUnsaved
            } else {
                GpuPauseGuardMode::WaitingAnswer
            },
            asked_draw_again: false,
            silent_since: None,
            hidden_unanswered_since: None,
        }
    }

    fn waiting_for_answer(&self) -> bool {
        self.mode == GpuPauseGuardMode::WaitingAnswer
    }

    fn evaluate(&mut self, now: Instant, input: GpuPauseGuardInput) -> GpuPauseGuardDecision {
        // Another GPU helper crash after the initial pause ends every kept-open page so no crash
        // loop continues.
        if self.paused_at_gpu_start > 0 && input.current_gpu_start > self.paused_at_gpu_start {
            return GpuPauseGuardDecision::Pause;
        }

        if self.mode == GpuPauseGuardMode::WaitingAnswer {
            if input.typed_in_frame || input.keep_awake_answer == Some(true) {
                self.mode = GpuPauseGuardMode::ProtectedUnsaved;
                self.hidden_unanswered_since = None;
            } else if input.keep_awake_answer == Some(false) {
                return GpuPauseGuardDecision::Pause;
            } else if !input.visible {
                let since = *self.hidden_unanswered_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= HIDDEN_UNANSWERED_TIMEOUT {
                    return GpuPauseGuardDecision::Pause;
                }
            } else {
                self.hidden_unanswered_since = None;
            }
        }

        if input.drew_after_pause {
            self.silent_since = None;
            self.asked_draw_again = false;
            return GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake: self.mode == GpuPauseGuardMode::WaitingAnswer,
                ask_draw_again: false,
            };
        }

        let mut ask_draw_again = false;
        if input.visible && !self.asked_draw_again {
            self.asked_draw_again = true;
            ask_draw_again = true;
        }

        if input.could_draw {
            let since = *self.silent_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= GPU_PAUSE_SILENT_TIMEOUT {
                return GpuPauseGuardDecision::Pause;
            }
        } else {
            // Hidden pages do not draw: never count off-screen time as silence.
            self.silent_since = None;
        }

        GpuPauseGuardDecision::KeepOpen {
            ask_keep_awake: self.mode == GpuPauseGuardMode::WaitingAnswer,
            ask_draw_again,
        }
    }
}

impl CefSurface {
    /// Begins (or re-checks on a subsequent GPU crash) pausing this windowless surface after
    /// repeated GPU helper losses, keeping pages with unsaved typed text open while they still
    /// draw.
    pub(super) fn pause_or_protect_windowless(&mut self, cx: &mut Context<Self>) {
        if !self.windowless {
            return;
        }
        let Some(typed_in_frame) = self
            .browser
            .as_ref()
            .map(|browser| browser.typed_in_frame())
        else {
            return;
        };
        let paused_at = crate::cef::paused_at_gpu_starts();
        let current_starts = crate::cef::gpu_process_starts();
        if paused_at > 0 && current_starts > paused_at {
            self.pause_windowless(cx);
            return;
        }
        if self._gpu_pause_guard.is_some() {
            return;
        }
        let started_at = Instant::now();
        if !typed_in_frame {
            self.ask_page_keep_awake();
        }
        let mut guard = GpuPauseGuard::new(paused_at, started_at, typed_in_frame);
        self._gpu_pause_guard = Some(cx.spawn(async move |surface, cx| {
            let mut fast_polls = 0u32;
            loop {
                let delay = if guard.waiting_for_answer() && fast_polls < GPU_PAUSE_FAST_POLLS {
                    fast_polls += 1;
                    GPU_PAUSE_ANSWER_POLL
                } else {
                    GPU_PAUSE_STEADY_POLL
                };
                cx.background_executor().timer(delay).await;
                let keep_watching = surface.update(cx, |surface, cx| {
                    surface.step_gpu_pause_guard(&mut guard, Instant::now(), cx)
                });
                match keep_watching {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(_) if surface.upgrade().is_some() => {}
                    Err(_) => return,
                }
            }
        }));
    }

    fn step_gpu_pause_guard(
        &mut self,
        guard: &mut GpuPauseGuard,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(browser) = self.browser.as_ref() else {
            return false;
        };
        let view = browser.offscreen_view();
        let asking = !view.frame_rate().external_begin_frame()
            || view.frame_rate().asked_within(Duration::from_secs(1));
        let drew_after_pause = !view.frames().picture_missing()
            && view.frame_rate().last_paint_gpu_start() >= guard.paused_at_gpu_start;
        let input = GpuPauseGuardInput {
            current_gpu_start: crate::cef::gpu_process_starts(),
            typed_in_frame: browser.typed_in_frame(),
            keep_awake_answer: browser.page_kept_awake_since(guard.started_at),
            visible: self.visible,
            could_draw: self.visible && asking,
            drew_after_pause,
        };
        match guard.evaluate(now, input) {
            GpuPauseGuardDecision::Pause => {
                self.pause_windowless(cx);
                false
            }
            GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake,
                ask_draw_again,
            } => {
                if ask_keep_awake {
                    self.ask_page_keep_awake();
                }
                if ask_draw_again {
                    browser.draw_again();
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_page_pauses_as_soon_as_keep_awake_answers_false() {
        let t0 = Instant::now();
        let mut guard = GpuPauseGuard::new(4, t0, false);
        assert_eq!(
            guard.evaluate(
                t0 + Duration::from_millis(50),
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: false,
                    keep_awake_answer: Some(false),
                    visible: true,
                    could_draw: true,
                    drew_after_pause: true,
                },
            ),
            GpuPauseGuardDecision::Pause
        );
    }

    #[test]
    fn page_with_unsaved_text_stays_open_while_drawing_and_pauses_on_next_crash() {
        let t0 = Instant::now();
        let mut guard = GpuPauseGuard::new(4, t0, false);
        // Static page with unsaved text: asks once to draw again, then stays open once painted.
        assert_eq!(
            guard.evaluate(
                t0 + Duration::from_millis(50),
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: false,
                    keep_awake_answer: Some(true),
                    visible: true,
                    could_draw: true,
                    drew_after_pause: false,
                },
            ),
            GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake: false,
                ask_draw_again: true,
            }
        );
        // Once it painted under start 4, it stays open indefinitely even if user momentarily edits
        // the box empty.
        assert_eq!(
            guard.evaluate(
                t0 + Duration::from_secs(30),
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: false,
                    keep_awake_answer: Some(false),
                    visible: true,
                    could_draw: true,
                    drew_after_pause: true,
                },
            ),
            GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake: false,
                ask_draw_again: false,
            }
        );
        // Another GPU helper crash (start 5 > 4) pauses it immediately.
        assert_eq!(
            guard.evaluate(
                t0 + Duration::from_secs(31),
                GpuPauseGuardInput {
                    current_gpu_start: 5,
                    typed_in_frame: false,
                    keep_awake_answer: Some(true),
                    visible: true,
                    could_draw: true,
                    drew_after_pause: true,
                },
            ),
            GpuPauseGuardDecision::Pause
        );
    }

    #[test]
    fn protected_page_pauses_when_silent_on_screen_but_not_while_hidden() {
        let t0 = Instant::now();
        let mut guard = GpuPauseGuard::new(4, t0, true);
        // Hidden tab with unsaved text never pauses for silence while off-screen.
        assert_eq!(
            guard.evaluate(
                t0 + Duration::from_secs(60),
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: true,
                    keep_awake_answer: None,
                    visible: false,
                    could_draw: false,
                    drew_after_pause: false,
                },
            ),
            GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake: false,
                ask_draw_again: false,
            }
        );
        // Shown on screen: asks once to draw again, starts silence timer.
        let t_show = t0 + Duration::from_secs(61);
        assert_eq!(
            guard.evaluate(
                t_show,
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: true,
                    keep_awake_answer: None,
                    visible: true,
                    could_draw: true,
                    drew_after_pause: false,
                },
            ),
            GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake: false,
                ask_draw_again: true,
            }
        );
        // Still silent after GPU_PAUSE_SILENT_TIMEOUT -> pauses.
        assert_eq!(
            guard.evaluate(
                t_show + GPU_PAUSE_SILENT_TIMEOUT,
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: true,
                    keep_awake_answer: None,
                    visible: true,
                    could_draw: true,
                    drew_after_pause: false,
                },
            ),
            GpuPauseGuardDecision::Pause
        );
    }

    #[test]
    fn unanswered_page_stays_open_while_drawing_and_pauses_if_hidden_timeout_elapses() {
        let t0 = Instant::now();
        let mut guard = GpuPauseGuard::new(4, t0, false);
        // Visible page that hasn't answered yet but still draws stays open and keeps asking.
        assert_eq!(
            guard.evaluate(
                t0 + Duration::from_secs(5),
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: false,
                    keep_awake_answer: None,
                    visible: true,
                    could_draw: true,
                    drew_after_pause: true,
                },
            ),
            GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake: true,
                ask_draw_again: false,
            }
        );
        // Hidden hung page that never answers pauses after HIDDEN_UNANSWERED_TIMEOUT.
        let t_hide = t0 + Duration::from_secs(6);
        assert_eq!(
            guard.evaluate(
                t_hide,
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: false,
                    keep_awake_answer: None,
                    visible: false,
                    could_draw: false,
                    drew_after_pause: false,
                },
            ),
            GpuPauseGuardDecision::KeepOpen {
                ask_keep_awake: true,
                ask_draw_again: false,
            }
        );
        assert_eq!(
            guard.evaluate(
                t_hide + HIDDEN_UNANSWERED_TIMEOUT,
                GpuPauseGuardInput {
                    current_gpu_start: 4,
                    typed_in_frame: false,
                    keep_awake_answer: None,
                    visible: false,
                    could_draw: false,
                    drew_after_pause: false,
                },
            ),
            GpuPauseGuardDecision::Pause
        );
    }
}
