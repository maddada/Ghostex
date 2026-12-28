//! Cooperative main-thread turn gate for `gx_store` wake loops (`host.rs`, `remote_clients.rs`).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::FutureExt as _;
use futures::channel::oneshot;
use gpui::AsyncApp;

/// Store pumps on the main thread may accumulate up to this much wall-clock work in one
/// event-loop turn before yielding so windows can draw, input can run, and the watchdog can tick.
pub(super) const PUMP_TURN_BUDGET: Duration = Duration::from_millis(8);

/// Upper bound on waiting for a window's `on_next_frame` callback before resuming pumps anyway
/// (for minimized, occluded, throttled, or headless windows).
const DRAW_WAIT_CAP: Duration = Duration::from_millis(16);

/// Short fallback when no window is open at all.
const NO_WINDOW_YIELD: Duration = Duration::from_millis(1);

enum Acquire {
    RunNow,
    Wait {
        rx: oneshot::Receiver<()>,
        schedule_reset: bool,
    },
}

#[derive(Default)]
struct TurnGate {
    spent: Duration,
    last_finished: Option<Instant>,
    reset_scheduled: bool,
    waiters: VecDeque<oneshot::Sender<()>>,
}

impl TurnGate {
    fn acquire(&mut self, now: Instant, granted: bool) -> Acquire {
        if !self.reset_scheduled
            && self.waiters.is_empty()
            && self
                .last_finished
                .is_some_and(|at| now.saturating_duration_since(at) >= DRAW_WAIT_CAP)
        {
            self.spent = Duration::ZERO;
            self.last_finished = None;
        }
        if self.spent < PUMP_TURN_BUDGET && (granted || self.waiters.is_empty()) {
            return Acquire::RunNow;
        }
        let (tx, rx) = oneshot::channel();
        if granted {
            // Preserve round-robin place when a woken waiter finds the turn already spent.
            self.waiters.push_front(tx);
        } else {
            self.waiters.push_back(tx);
        }
        let schedule_reset = !self.reset_scheduled;
        if schedule_reset {
            self.reset_scheduled = true;
        }
        Acquire::Wait { rx, schedule_reset }
    }

    fn finish(&mut self, elapsed: Duration, now: Instant) -> bool {
        self.spent = self.spent.saturating_add(elapsed);
        self.last_finished = Some(now);
        if self.spent < PUMP_TURN_BUDGET {
            self.wake_one();
        }
        // Invariant: if any waiters remain, a reset must stay armed so no cancelled task can
        // strand the rest of the queue.
        if !self.waiters.is_empty() && !self.reset_scheduled {
            self.reset_scheduled = true;
            return true;
        }
        false
    }

    fn complete_reset(&mut self) -> bool {
        self.reset_scheduled = false;
        self.spent = Duration::ZERO;
        self.last_finished = None;
        self.wake_one();
        if !self.waiters.is_empty() {
            self.reset_scheduled = true;
            return true;
        }
        false
    }

    fn wake_one(&mut self) {
        while let Some(tx) = self.waiters.pop_front() {
            if tx.send(()).is_ok() {
                break;
            }
        }
    }
}

thread_local! {
    static TURN_GATE: RefCell<TurnGate> = RefCell::new(TurnGate::default());
}

/// Waits until the main thread has pump budget in the current turn. Fast path returns immediately
/// without allocating or touching the scheduler when budget remains and nobody is waiting ahead.
///
/// CDXC:Sidebar 2026-12-28 WHY:
/// `start_gx_store_client` and `start_gx_store_remote_client` looped `while wakes.next().await.is_some()` and drained `try_recv()` synchronously, staying inside one `Runnable::run()` poll whenever frames arrived faster than a single pump completed, and multiple windows and remote wake tasks queued in the same `calloop` idle batch also ran back-to-back before the next draw or watchdog tick, turning ~150-300 ms pumps into 4-12 s freezes across Classic and Flow. Capping consecutive store-pump work to one turn budget and yielding until a window draws its next frame (capped at one 60 Hz interval when no window draws) keeps the window responsive without dropping or reordering any event.
pub(super) async fn wait_for_turn(cx: &mut AsyncApp) {
    let mut granted = false;
    loop {
        let step = TURN_GATE.with(|cell| cell.borrow_mut().acquire(Instant::now(), granted));
        match step {
            Acquire::RunNow => return,
            Acquire::Wait { rx, schedule_reset } => {
                if schedule_reset {
                    schedule_turn_reset(cx);
                }
                if rx.await.is_err() {
                    return;
                }
                granted = true;
            }
        }
    }
}

/// Records the wall-clock time spent in one store pump and wakes the next queued waiter if turn
/// budget still remains.
pub(super) fn finish_turn(elapsed: Duration, cx: &mut AsyncApp) {
    let schedule_reset = TURN_GATE.with(|cell| cell.borrow_mut().finish(elapsed, Instant::now()));
    if schedule_reset {
        schedule_turn_reset(cx);
    }
}

fn schedule_turn_reset(cx: &mut AsyncApp) {
    let (tx, rx) = oneshot::channel::<()>();
    let trigger = Rc::new(Cell::new(Some(tx)));
    let mut armed_frame = false;
    let _ = cx.update(|app| {
        for handle in app.windows() {
            let trigger = Rc::clone(&trigger);
            if handle
                .update(app, |_, window, _| {
                    window.on_next_frame(move |_, _| {
                        if let Some(tx) = trigger.take() {
                            let _ = tx.send(());
                        }
                    });
                })
                .is_ok()
            {
                armed_frame = true;
            }
        }
    });
    let fallback = match armed_frame {
        true => DRAW_WAIT_CAP,
        false => NO_WINDOW_YIELD,
    };
    cx.spawn(async move |cx| {
        let timer = cx.background_executor().timer(fallback).fuse();
        futures::pin_mut!(timer);
        let mut rx = rx.fuse();
        futures::select_biased! {
            _ = rx => {}
            _ = timer => {
                let _ = trigger.take();
            }
        }
        let schedule_next = TURN_GATE.with(|cell| cell.borrow_mut().complete_reset());
        if schedule_next {
            schedule_turn_reset(cx);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_yields_across_waiters_in_round_robin_order_and_never_strands_dropped_tasks() {
        let t0 = Instant::now();
        let mut gate = TurnGate::default();

        // Fast pumps under budget proceed immediately with zero scheduling.
        assert!(matches!(gate.acquire(t0, false), Acquire::RunNow));
        assert!(!gate.finish(Duration::from_millis(2), t0 + Duration::from_millis(2)));
        assert!(matches!(
            gate.acquire(t0 + Duration::from_millis(2), false),
            Acquire::RunNow
        ));

        // A heavy pump exhausts the turn; subsequent local/remote/other-window callers park FIFO.
        let t1 = t0 + Duration::from_millis(122);
        assert!(!gate.finish(Duration::from_millis(120), t1));

        let (mut rx1, rx2, mut rx3) = match (
            gate.acquire(t1, false),
            gate.acquire(t1, false),
            gate.acquire(t1, false),
        ) {
            (
                Acquire::Wait {
                    rx: rx1,
                    schedule_reset: true,
                },
                Acquire::Wait {
                    rx: rx2,
                    schedule_reset: false,
                },
                Acquire::Wait {
                    rx: rx3,
                    schedule_reset: false,
                },
            ) => (rx1, rx2, rx3),
            _ => panic!("expected first waiter to arm reset and remaining waiters to share it"),
        };

        // First frame draw resets the budget, wakes rx1 only, and keeps reset armed for rx2/rx3.
        assert!(gate.complete_reset());
        assert_eq!(rx1.try_recv(), Ok(Some(())));
        assert_eq!(rx3.try_recv(), Ok(None));
        assert!(matches!(gate.acquire(t1, true), Acquire::RunNow));

        // Drop rx2 before its turn; reset is already armed from complete_reset, so finish does not
        // double-arm it, and the next reset skips the dropped receiver and wakes rx3 directly.
        drop(rx2);
        assert!(!gate.finish(Duration::from_millis(40), t1 + Duration::from_millis(40)));
        assert!(!gate.complete_reset());
        assert_eq!(rx3.try_recv(), Ok(Some(())));

        // After an idle gap >= DRAW_WAIT_CAP with no waiters, budget resets automatically.
        let t2 = t1 + Duration::from_millis(200);
        assert!(!gate.finish(Duration::from_millis(50), t2));
        assert!(matches!(
            gate.acquire(t2 + DRAW_WAIT_CAP, false),
            Acquire::RunNow
        ));
    }
}
