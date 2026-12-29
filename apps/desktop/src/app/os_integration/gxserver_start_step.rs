//! The threads the start of gxserver runs on.

use std::time::Duration;

use futures::channel::oneshot;

/// Runs one blocking step of starting or stopping the local gxserver on a thread of its own.
///
/// CDXC:ServerDaemon 2026-12-29 WHY:
/// On Linux the background executor has as many threads as the computer has cores, and calls that
/// wait up to 20 s for gxserver (every open chat's first reads, `native_chat/rpc.rs`) can hold all
/// of them. A start that waits for one of those threads is what they are waiting for. macOS and
/// Windows add threads when theirs are blocked.
pub(crate) async fn start_step<R: Send + 'static>(step: impl FnOnce() -> R + Send + 'static) -> R {
    let (sender, receiver) = oneshot::channel();
    std::thread::Builder::new()
        .name("ghostex-server-start".into())
        .spawn(move || {
            let _ = sender.send(step());
        })
        .expect("a thread for the start of gxserver");
    receiver.await.expect("the start step ran to its end")
}

/// Waits between two steps. `BackgroundExecutor::timer` ends on one of those threads too, so an
/// update stood still between the stop of the old gxserver and the start of the new one.
pub(crate) async fn start_pause(duration: Duration) {
    start_step(move || std::thread::sleep(duration)).await;
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn a_start_goes_on_while_every_worker_thread_waits_for_gxserver() {
        use super::*;
        use futures::{FutureExt as _, executor::block_on};
        use std::sync::{Arc, Mutex, mpsc};

        let background = gpui_platform::background_executor();
        let workers = std::thread::available_parallelism().map_or(2, |count| count.get().max(2));
        let (open, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let (held, holds) = mpsc::channel();
        let calls: Vec<_> = (0..workers)
            .map(|_| {
                let (gate, held) = (gate.clone(), held.clone());
                background.spawn(async move {
                    held.send(()).unwrap();
                    let _ = gate.lock().unwrap().recv();
                })
            })
            .collect();
        for _ in 0..workers {
            holds.recv_timeout(Duration::from_secs(20)).unwrap();
        }

        let mut timer = background.timer(Duration::from_millis(1));
        block_on(start_pause(Duration::from_millis(100)));
        assert_eq!(block_on(start_step(|| 7)), 7);
        // The executor's own timer is still waiting for a thread: the start can't use it.
        assert!((&mut timer).now_or_never().is_none());

        drop(open);
        block_on(timer);
        for call in calls {
            block_on(call);
        }
    }

    #[test]
    fn the_start_and_the_stop_of_gxserver_use_no_timer_of_the_executor() {
        for source in [
            include_str!("gxserver_bootstrap.rs"),
            include_str!("gxserver_stop_and_workspace_sleep.rs"),
        ] {
            assert!(!source.contains(".timer("), "use start_pause");
        }
    }
}
