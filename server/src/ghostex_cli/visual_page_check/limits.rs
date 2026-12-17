//! How much page checking this computer does at once, whoever asks.

use std::{
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use crate::ghostex_cli::rpc::{CliError, CliResult};

/// One check's browser is ended after this long, whatever its page is doing.
pub(super) const RUN_TIME_LIMIT: Duration = Duration::from_secs(120);
/// How long a check waits for its turn.
pub(super) const TURN_TIME_LIMIT: Duration = Duration::from_secs(120);
/// Browsers open at once, and checks waiting behind them; one more is told to try again.
const RUNNING_MAX: usize = 2;
const WAITING_MAX: usize = 16;

struct Queue {
    running: usize,
    waiting: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    running: 0,
    waiting: 0,
});
static FREED: Condvar = Condvar::new();

/// The right to run one browser, given back when dropped.
pub(super) struct Turn(());

impl Turn {
    pub(super) fn take() -> CliResult<Turn> {
        let busy = || {
            CliError::Other(
                "Too many pages are being checked at once on this computer. Try again in a minute."
                    .to_string(),
            )
        };
        let mut queue = queue();
        if queue.running >= RUNNING_MAX && queue.waiting >= WAITING_MAX {
            return Err(busy());
        }
        queue.waiting += 1;
        let (mut queue, _) = FREED
            .wait_timeout_while(queue, TURN_TIME_LIMIT, |queue| queue.running >= RUNNING_MAX)
            .unwrap_or_else(PoisonError::into_inner);
        queue.waiting -= 1;
        if queue.running >= RUNNING_MAX {
            return Err(busy());
        }
        queue.running += 1;
        Ok(Turn(()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        queue().running -= 1;
        FREED.notify_one();
    }
}

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}
