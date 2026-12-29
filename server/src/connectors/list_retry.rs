//! Asks a connector for its tools again after it failed, so running chats get them once it works.
//!
//! CDXC:Connectors 2026-12-30 WHY:
//! A chat's helper asks for the tools at its start and after an announced change only. When Executor or Composio failed at the first lookup and worked a minute later, nobody announced that, and the chat went on without those tools (PM: "ask again in the background with growing pauses and announce it once it works").

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::managed_tools::probe_cache::backoff_pause;

/// How long a tool list waits for a connector that is being asked again already.
const KNOWN_SILENT: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1_000 });

/// The connectors being asked again, one thread each.
pub(super) struct Retries {
    state: Mutex<State>,
    wake: Condvar,
    first_pause: Duration,
    longest_pause: Duration,
}

struct State {
    /// Each source, and whether its next try is due now.
    asking: Option<HashMap<String, bool>>,
    /// Moves when gxserver stops, which ends the threads of before.
    stops: u64,
}

impl State {
    fn due(&self, source: &str) -> bool {
        let asking = self.asking.as_ref();
        asking.is_some_and(|asking| asking.get(source) == Some(&true))
    }

    fn set_due(&mut self, source: &str, due: bool) {
        if let Some(entry) = self
            .asking
            .as_mut()
            .and_then(|asking| asking.get_mut(source))
        {
            *entry = due;
        }
    }
}

/// Forgets the source when its thread ends, also by a panic.
struct Asking {
    retries: &'static Retries,
    source: String,
}

impl Drop for Asking {
    fn drop(&mut self) {
        if let Some(asking) = &mut self.retries.state().asking {
            asking.remove(&self.source);
        }
    }
}

pub(super) static RETRIES: Retries =
    Retries::new(Duration::from_secs(30), Duration::from_secs(10 * 60));

impl Retries {
    pub(super) const fn new(first_pause: Duration, longest_pause: Duration) -> Self {
        Self {
            state: Mutex::new(State {
                asking: None,
                stops: 0,
            }),
            wake: Condvar::new(),
            first_pause,
            longest_pause,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How long a tool list waits for `source`: `at_most`, but only shortly while it is asked again
    /// anyway. A change announced during a lookup makes the next chats look up once more, and they
    /// would wait for the same silent connector a second time.
    pub(super) fn patience(&self, source: &str, at_most: Duration) -> Duration {
        let asking = self
            .state()
            .asking
            .as_ref()
            .is_some_and(|asking| asking.contains_key(source));
        if asking {
            at_most.min(KNOWN_SILENT)
        } else {
            at_most
        }
    }

    /// Runs `attempt` after growing pauses until it says it is over, unless `source` is asked
    /// again already. The attempt announces its own change.
    pub(super) fn ask_again(
        &'static self,
        source: &str,
        mut attempt: impl FnMut() -> bool + Send + 'static,
    ) {
        let stops = {
            let mut state = self.state();
            let asking = state.asking.get_or_insert_default();
            if asking.contains_key(source) {
                return;
            }
            asking.insert(source.to_string(), false);
            state.stops
        };
        let asking = Asking {
            retries: self,
            source: source.to_string(),
        };
        let _ = std::thread::Builder::new()
            .name("connector-retry".into())
            .spawn(move || {
                for failures in 1u32.. {
                    // A fifth more or less, so sources that failed together aren't asked together.
                    let pause = backoff_pause(failures, self.first_pause, self.longest_pause)
                        .mul_f64(0.8 + 0.4 * rand::random::<f64>());
                    let (mut state, _) = self
                        .wake
                        .wait_timeout_while(self.state(), pause, |state| {
                            state.stops == stops && !state.due(&asking.source)
                        })
                        .unwrap_or_else(PoisonError::into_inner);
                    let stopped = state.stops != stops;
                    state.set_due(&asking.source, false);
                    drop(state);
                    if stopped || attempt() {
                        return;
                    }
                }
            });
    }

    /// `source` answered a tool list too late: its retry tries now, finds the tools and announces
    /// them.
    pub(super) fn answered_late(&self, source: &str) {
        self.state().set_due(source, true);
        self.wake.notify_all();
    }

    /// Ends every retry when gxserver stops.
    pub(super) fn stop(&self) {
        self.state().stops += 1;
        self.wake.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn retries(pause: Duration) -> &'static Retries {
        Box::leak(Box::new(Retries::new(pause, pause * 4)))
    }

    fn wait_until_idle(retries: &Retries) {
        for _ in 0..500 {
            if retries
                .state()
                .asking
                .as_ref()
                .is_none_or(HashMap::is_empty)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("still asking");
    }

    #[test]
    fn a_failed_source_is_asked_by_one_thread_until_it_answers() {
        let retries = retries(Duration::from_millis(20));
        let (sender, asked) = mpsc::channel();
        for _ in 0..140 {
            let (sender, mut tries) = (sender.clone(), 0);
            retries.ask_again("executor", move || {
                tries += 1;
                sender.send(tries).unwrap();
                tries == 3
            });
        }
        drop(sender);
        assert_eq!(asked.iter().collect::<Vec<_>>(), [1, 2, 3]);
        wait_until_idle(retries);
        let (sender, asked) = mpsc::channel();
        retries.ask_again("executor", move || sender.send(()).is_ok());
        assert_eq!(asked.iter().count(), 1, "a later failure is asked again");
    }

    #[test]
    fn a_late_answer_is_announced_at_once() {
        let retries = retries(Duration::from_secs(60));
        let (sender, asked) = mpsc::channel();
        retries.answered_late("executor");
        retries.ask_again("executor", move || sender.send(()).is_err());
        assert!(asked.recv_timeout(Duration::from_millis(50)).is_err());
        for _ in 0..2 {
            retries.answered_late("executor");
            asked.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(
                asked.recv_timeout(Duration::from_millis(50)).is_err(),
                "one try each"
            );
        }
        drop(asked);
        retries.answered_late("executor");
        wait_until_idle(retries);
    }

    #[test]
    fn a_stop_ends_the_pause_without_another_try() {
        let retries = retries(Duration::from_secs(60));
        let (sender, asked) = mpsc::channel::<()>();
        retries.ask_again("executor", move || sender.send(()).is_ok());
        retries.stop();
        assert_eq!(
            asked.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        wait_until_idle(retries);
    }
}
