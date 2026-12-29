//! The threads the start of gxserver runs on.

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
