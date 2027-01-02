//! A reconnect must not ask for the old port until the old listener and its
//! reservation are both gone. Several windows can stop links to the same machine.

use std::sync::{Condvar, Mutex};

static STOPPING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FINISHED: Condvar = Condvar::new();

struct PendingStop(String);

impl Drop for PendingStop {
    fn drop(&mut self) {
        let mut pending = STOPPING.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(i) = pending.iter().position(|id| id == &self.0) {
            pending.swap_remove(i);
        }
        FINISHED.notify_all();
    }
}

// The OS can refuse to start a thread. Dropping its closure then runs the
// same cleanup here, before the PendingStop field releases the waiters.
struct StopOnDrop<F: FnOnce()> {
    stop: Option<F>,
    _pending: PendingStop,
}

impl<F: FnOnce()> Drop for StopOnDrop<F> {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

pub(crate) fn stop_in_background(machine: &str, stop: impl FnOnce() + Send + 'static) {
    STOPPING
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push(machine.to_owned());
    let task = StopOnDrop {
        stop: Some(stop),
        _pending: PendingStop(machine.to_owned()),
    };
    let _ = std::thread::Builder::new()
        .name("ghostex-remote-stop".into())
        .spawn(move || drop(task));
}

/// Only the connection worker waits for a machine. At exit, wait for every
/// outstanding stop, including links removed from their windows before quit.
pub(crate) fn wait_for_stops(machine: Option<&str>) {
    let pending = STOPPING.lock().unwrap_or_else(|err| err.into_inner());
    drop(
        FINISHED
            .wait_while(pending, |pending| {
                pending
                    .iter()
                    .any(|id| machine.is_none_or(|wanted| wanted == id))
            })
            .unwrap_or_else(|err| err.into_inner()),
    );
}
