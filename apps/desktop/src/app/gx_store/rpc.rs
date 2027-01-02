//! `gx_rpc`: the one way a Rust executor file calls gxserver. The GPUI web build has a file of the
//! same name and signature that performs the call with `fetch`
//! (`apps/gpui-web/src/app/gx_store/rpc.rs`), so an executor that uses only this function (and no
//! CEF, AppKit or desktop window API) can be symlinked into the web build unchanged.
//!
//! CDXC:ServerApi 2026-09-25 WHY:
//! The app runtime port (docs/2026-09-25/app-runtime-port/PLAN.md) moved about 27k lines of
//! QuickJS into Rust that must also run in the web build. The desktop had about 110 blocking
//! `TcpStream` call sites and the web build calls `fetch`, with no shared seam, so each ported
//! executor would have had to be written twice. This is the seam, in the shape
//! `native_chat/rpc.rs` already proved: an async function, same signature on both builds.
//!
//! Unlike `native_chat/rpc.rs`, the desktop body does not block the thread that awaits it: the
//! blocking request runs on a thread of its own and the future only waits for the answer, so a
//! caller may await it from `cx.spawn` on the main thread as well as from the background
//! executor. The future is `Send`.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/rpc_types.rs (the shared error type),
//! docs/2026-09-25/app-runtime-port/LEDGER.md (how families use it).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use futures::channel::oneshot;
use serde_json::Value;

use super::rpc_types::GxRpcError;
use crate::app::helpers::{
    GXSERVER_BACKGROUND_RESTART_WAIT, gpui_remote_gxserver_post_typed_operation,
    gxserver_post_typed_operation_waiting_out_restart,
};
use crate::app::model::GpuiRemoteGxserverRequestTarget;

/// The old QuickJS runtime's `fetch` ran under the same 60-second global timeout.
const GX_RPC_TIMEOUT: Duration = Duration::from_secs(60);

/// Calls `path` (`/api/...`) with `params` on the local gxserver, or on the remote machine whose
/// tunnel `remote` names, and returns the envelope's `result`.
pub(crate) async fn gx_rpc(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    path: &str,
    params: Value,
) -> Result<Value, GxRpcError> {
    gx_rpc_with_timeout(remote, path, params, GX_RPC_TIMEOUT).await
}

/// [`gx_rpc`] with its own time limit, for the calls the old runtime gave a longer one than the
/// default: a commit message an agent writes, a worktree cut on the far side of a tunnel.
pub(crate) async fn gx_rpc_with_timeout(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    path: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, GxRpcError> {
    use crate::app::project_file_trust as trust;
    // A new worktree of a repository whose project file is not trusted yet: gxserver refuses
    // before it creates anything, the user answers "Trust <project>'s project file?", and the
    // request goes again (app/project_file_trust.rs).
    if !trust::marks(path, &params) {
        return gx_rpc_once(remote, path, params, timeout).await;
    }
    let first = gx_rpc_once(remote.clone(), path, trust::marked(&params, true), timeout).await;
    let refused =
        matches!(&first, Err(error) if error.code.as_deref() == Some(trust::TRUST_ERROR_CODE));
    let Some(project_id) = trust::project_id(&params).filter(|_| refused) else {
        return first;
    };
    let status = serde_json::json!({ "projectId": project_id });
    let Ok(status) = gx_rpc_once(
        remote.clone(),
        trust::PROJECT_FILE_PATH,
        status,
        GX_RPC_TIMEOUT,
    )
    .await
    else {
        return first;
    };
    let trusted = trust::ask(&status).await
        && gx_rpc_once(
            remote.clone(),
            trust::PROJECT_FILE_PATH,
            serde_json::json!({ "projectId": project_id, "action": "trust" }),
            GX_RPC_TIMEOUT,
        )
        .await
        .is_ok();
    // Trusted: the mark finds the file trusted now. Not now: no mark, so no file this time.
    gx_rpc_once(remote, path, trust::marked(&params, trusted), timeout).await
}

/// Elastic bounded worker pool for blocking `gx_rpc` HTTP calls.
///
/// Replaces spawning a fresh OS thread per RPC while keeping separate capacity for local and
/// remote calls so stalled remote tunnels can never starve local gxserver traffic. Remote pools
/// also cap concurrent workers per `machine_id` so one stalled computer cannot starve healthy
/// remote machines. Idle workers exit after `RPC_POOL_IDLE_TIMEOUT`.
struct GxRpcThreadPool {
    name: &'static str,
    max_workers: usize,
    max_per_key: Option<usize>,
    state: Mutex<GxRpcPoolState>,
    wake: Condvar,
}

type RpcJob = (Option<String>, Box<dyn FnOnce() + Send + 'static>);

struct GxRpcPoolState {
    queue: VecDeque<RpcJob>,
    in_flight_by_key: HashMap<String, usize>,
    workers: usize,
    idle_workers: usize,
}

impl GxRpcPoolState {
    fn key_is_eligible(&self, key: Option<&str>, max_per_key: Option<usize>) -> bool {
        let (Some(key), Some(limit)) = (key, max_per_key) else {
            return true;
        };
        self.in_flight_by_key.get(key).copied().unwrap_or(0) < limit
    }

    fn has_eligible(&self, max_per_key: Option<usize>) -> bool {
        self.queue
            .iter()
            .any(|(key, _)| self.key_is_eligible(key.as_deref(), max_per_key))
    }

    /// Counts queued jobs that can run concurrently right now under `max_per_key`, so a burst of
    /// jobs for healthy machines spawns additional workers instead of piling behind one waking
    /// idle thread.
    fn eligible_queued(&self, max_per_key: Option<usize>) -> usize {
        let Some(limit) = max_per_key else {
            return self.queue.len();
        };
        let mut reserved: HashMap<&str, usize> = HashMap::new();
        let mut eligible = 0usize;
        for (key, _) in &self.queue {
            match key.as_deref() {
                None => eligible += 1,
                Some(key) => {
                    let active = self.in_flight_by_key.get(key).copied().unwrap_or(0);
                    let planned = reserved.entry(key).or_insert(0);
                    if active + *planned < limit {
                        *planned += 1;
                        eligible += 1;
                    }
                }
            }
        }
        eligible
    }

    fn pop_eligible(&mut self, max_per_key: Option<usize>) -> Option<RpcJob> {
        let index = self
            .queue
            .iter()
            .position(|(key, _)| self.key_is_eligible(key.as_deref(), max_per_key))?;
        let (key, job) = self.queue.remove(index)?;
        if let Some(ref key) = key
            && max_per_key.is_some()
        {
            *self.in_flight_by_key.entry(key.clone()).or_insert(0) += 1;
        }
        Some((key, job))
    }
}

struct InFlightKeyGuard {
    pool: Arc<GxRpcThreadPool>,
    key: Option<String>,
}

impl Drop for InFlightKeyGuard {
    fn drop(&mut self) {
        if let Some(key) = self.key.take()
            && self.pool.max_per_key.is_some()
        {
            let mut state = self
                .pool
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(count) = state.in_flight_by_key.get_mut(&key) {
                if *count <= 1 {
                    state.in_flight_by_key.remove(&key);
                } else {
                    *count -= 1;
                }
            }
            self.pool.wake.notify_all();
        }
    }
}

const RPC_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const LOCAL_RPC_POOL_MAX_WORKERS: usize = 16;
const REMOTE_RPC_POOL_MAX_WORKERS: usize = 32;
const REMOTE_RPC_POOL_MAX_PER_MACHINE: usize = 6;

impl GxRpcThreadPool {
    fn new(name: &'static str, max_workers: usize, max_per_key: Option<usize>) -> Arc<Self> {
        Arc::new(Self {
            name,
            max_workers,
            max_per_key,
            state: Mutex::new(GxRpcPoolState {
                queue: VecDeque::new(),
                in_flight_by_key: HashMap::new(),
                workers: 0,
                idle_workers: 0,
            }),
            wake: Condvar::new(),
        })
    }

    fn execute(
        self: &Arc<Self>,
        key: Option<String>,
        job: impl FnOnce() + Send + 'static,
    ) -> Result<(), ()> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let eligible = state.key_is_eligible(key.as_deref(), self.max_per_key);
        state.queue.push_back((key, Box::new(job)));
        if !eligible {
            // Another worker on this key is already active and will pick up the next item when it finishes.
            return Ok(());
        }
        if state.eligible_queued(self.max_per_key) <= state.idle_workers {
            self.wake.notify_one();
            return Ok(());
        }
        if state.workers >= self.max_workers {
            self.wake.notify_one();
            return Ok(());
        }
        state.workers += 1;
        drop(state);
        let pool = Arc::clone(self);
        if std::thread::Builder::new()
            .name(self.name.into())
            .spawn(move || pool.worker_loop())
            .is_err()
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.workers = state.workers.saturating_sub(1);
            if state.workers > 0 {
                self.wake.notify_all();
                return Ok(());
            }
            let _ = state.queue.pop_back();
            return Err(());
        }
        Ok(())
    }

    fn worker_loop(self: Arc<Self>) {
        loop {
            let (key, job) = {
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(item) = state.pop_eligible(self.max_per_key) {
                    item
                } else {
                    state.idle_workers += 1;
                    let (mut state, wait) = self
                        .wake
                        .wait_timeout_while(state, RPC_POOL_IDLE_TIMEOUT, |s| {
                            !s.has_eligible(self.max_per_key)
                        })
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state.idle_workers = state.idle_workers.saturating_sub(1);
                    match state.pop_eligible(self.max_per_key) {
                        Some(item) => item,
                        None if wait.timed_out() => {
                            state.workers = state.workers.saturating_sub(1);
                            return;
                        }
                        None => continue,
                    }
                }
            };
            let _guard = InFlightKeyGuard {
                pool: Arc::clone(&self),
                key,
            };
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        }
    }
}

fn gx_rpc_pool(is_remote: bool) -> &'static Arc<GxRpcThreadPool> {
    static LOCAL: OnceLock<Arc<GxRpcThreadPool>> = OnceLock::new();
    static REMOTE: OnceLock<Arc<GxRpcThreadPool>> = OnceLock::new();
    if is_remote {
        REMOTE.get_or_init(|| {
            GxRpcThreadPool::new(
                "ghostex-gx-rpc-remote",
                REMOTE_RPC_POOL_MAX_WORKERS,
                Some(REMOTE_RPC_POOL_MAX_PER_MACHINE),
            )
        })
    } else {
        LOCAL.get_or_init(|| {
            GxRpcThreadPool::new("ghostex-gx-rpc", LOCAL_RPC_POOL_MAX_WORKERS, None)
        })
    }
}

/// Runs `call`, which blocks until gxserver answers, on the local pool. A call nobody waits for any
/// more before its turn came isn't made, as a dropped task of the background executor isn't.
///
/// CDXC:ServerDaemon 2026-12-29 WHY:
/// The background executor has as many threads as the computer has cores on Linux, and these calls
/// wait up to 20 s for a gxserver that is not up yet. The sidebar's first calls after an update held
/// all of them, and the start of gxserver waited for one ("busy" for minutes).
pub(crate) async fn on_local_pool<R: Send + 'static>(
    call: impl FnOnce() -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    let (sender, receiver) = oneshot::channel();
    let queued = gx_rpc_pool(false).execute(None, move || {
        if !sender.is_canceled() {
            let _ = sender.send(call());
        }
    });
    if queued.is_err() {
        return Err("Could not start the gxserver request.".to_string());
    }
    receiver
        .await
        .unwrap_or_else(|_| Err("The gxserver request was dropped.".to_string()))
}

/// Runs `call`, which blocks on a remote computer's gxserver tunnel, on the remote pool with
/// per-machine fairness so one stalled machine cannot starve healthy remote machines or the GPUI
/// background executor.
pub(crate) async fn on_remote_pool<R: Send + 'static>(
    machine_id: String,
    call: impl FnOnce() -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    let (sender, receiver) = oneshot::channel();
    let queued = gx_rpc_pool(true).execute(Some(machine_id), move || {
        if !sender.is_canceled() {
            let _ = sender.send(call());
        }
    });
    if queued.is_err() {
        return Err("Could not start the remote gxserver request.".to_string());
    }
    receiver
        .await
        .unwrap_or_else(|_| Err("The remote gxserver request was dropped.".to_string()))
}

async fn gx_rpc_once(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    path: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, GxRpcError> {
    let (sender, receiver) = oneshot::channel();
    let owned_path = path.to_string();
    let pool = gx_rpc_pool(remote.is_some());
    let key = remote.as_ref().map(|target| target.machine_id.clone());
    let queued = pool.execute(key, move || {
        // A queued mutation (including Send) still belongs to the user if its view closes.
        let response = match remote {
            Some(target) => {
                gpui_remote_gxserver_post_typed_operation(&target, &owned_path, &params, timeout)
            }
            // CDXC:ServerDaemon 2026-11-16 WHY: the app draws its saved sidebar and starts
            // its calls before gxserver is up after a rebuild (the warm start), and a closed
            // port failed each of them at once although gxserver answered seconds later. This
            // call has a thread of its own, so it waits for gxserver within its own limit.
            None => gxserver_post_typed_operation_waiting_out_restart(
                &owned_path,
                &params,
                timeout,
                timeout.min(GXSERVER_BACKGROUND_RESTART_WAIT),
            ),
        };
        let result = match response {
            Ok((status, body)) => match serde_json::from_str::<Value>(&body) {
                Ok(envelope) => GxRpcError::from_envelope(&owned_path, Some(status), envelope),
                Err(_) => Err(GxRpcError::transport(
                    &owned_path,
                    "Ghostex's answer couldn't be read. Try again.",
                )),
            },
            Err(message) => Err(GxRpcError::unanswered(
                &owned_path,
                crate::app::helpers::gxserver_error_for_people(&owned_path, message),
            )),
        };
        let _ = sender.send(result);
    });
    if queued.is_err() {
        return Err(GxRpcError::transport(
            path,
            "Could not start the gxserver request.",
        ));
    }
    receiver.await.unwrap_or_else(|_| {
        Err(GxRpcError::transport(
            path,
            "The gxserver request was dropped.",
        ))
    })
}

/// The typed-operation call the store's sidebar action files make: `gpui_gxserver_rpc_result`
/// (its error text and its result check unchanged) run on the local pool ([`on_local_pool`]).
///
/// CDXC:WebGpui 2026-09-25 WHY:
/// Those files (sleep, wake, close, fork, flags, snooze, the order writes, the client documents'
/// pushes) predate `gx_rpc` and blocked a background thread on the helper inline, which a page
/// cannot do. Moving that one expression behind this name lets the GPUI web build compile the
/// same files with a `fetch` twin of the same signature (`apps/gpui-web/src/app/gx_store/rpc.rs`)
/// while the desktop keeps the call, the error strings and the timeout it had. It runs off the main
/// thread, so it also waits out a gxserver that is not up yet within that timeout.
pub(crate) fn gxserver_rpc_result_task(
    background: &gpui::BackgroundExecutor,
    path: &str,
    params: Value,
    timeout: Duration,
) -> gpui::Task<Result<Value, String>> {
    let path = path.to_string();
    background.spawn(on_local_pool(move || {
        crate::app::helpers::gpui_gxserver_rpc_result_waiting_out_restart(&path, &params, timeout)
    }))
}

/// The launcher's and Switch Account's local `/api/agentAccounts` call
/// (`gx_store/sidebar_accounts.rs`): the typed-operation POST with the envelope read the way the
/// runtime's client read it (gx-core `agent_accounts_http_answer`, so the daemon's own error
/// sentence is what the page shows), on the local pool ([`on_local_pool`]).
///
/// CDXC:WebGpui 2026-10-17 WHY:
/// `sidebar_accounts.rs` blocked a background thread on this POST inline, which a page cannot do,
/// so the GPUI web build left the whole file out and its New session menu started no agent. Behind
/// this name the web build compiles the same file with a `fetch` twin
/// (`apps/gpui-web/src/app/gx_store/rpc.rs`).
pub(crate) fn agent_accounts_local_task(
    background: &gpui::BackgroundExecutor,
    params: Value,
    timeout: Duration,
) -> gpui::Task<Result<Value, String>> {
    background.spawn(on_local_pool(move || {
        let (status, body) = gxserver_post_typed_operation_waiting_out_restart(
            ghostex_gx_core::AGENT_ACCOUNTS_PATH,
            &params,
            timeout,
            timeout.min(GXSERVER_BACKGROUND_RESTART_WAIT),
        )?;
        ghostex_gx_core::agent_accounts_http_answer(status, &body)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt as _;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    #[test]
    fn calls_that_wait_for_gxserver_leave_the_background_threads_alone() {
        let (open, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let made = Arc::new(AtomicUsize::new(0));
        let call = || {
            let (gate, made) = (gate.clone(), made.clone());
            on_local_pool(move || {
                made.fetch_add(1, Ordering::SeqCst);
                let _ = gate.lock().unwrap().recv();
                Ok(())
            })
        };
        // More than the pool has threads, all polled from this one thread: none of them holds it.
        let mut waiting: Vec<_> = (0..LOCAL_RPC_POOL_MAX_WORKERS + 4)
            .map(|_| Box::pin(call()))
            .collect();
        let mut dropped = Box::pin(call());
        for call in waiting.iter_mut().chain([&mut dropped]) {
            assert!(call.now_or_never().is_none());
        }
        // The start of gxserver, which ends their wait, gets its turn all the same.
        let step = crate::app::os_integration::gxserver_start_step::start_step(|| 7);
        assert_eq!(futures::executor::block_on(step), 7);

        drop(dropped);
        drop(open);
        for call in waiting {
            assert_eq!(futures::executor::block_on(call), Ok(()));
        }
        // The one nobody waited for any more was never made.
        assert_eq!(made.load(Ordering::SeqCst), LOCAL_RPC_POOL_MAX_WORKERS + 4);
    }

    #[test]
    fn stalled_remote_machine_does_not_starve_other_remote_machines() {
        let pool = GxRpcThreadPool::new("test-remote-fair", 4, Some(2));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let (started_tx, started_rx) = mpsc::channel::<()>();
        // Fill the slow machine's per-machine cap (2 active) plus 2 queued behind it.
        for _ in 0..4 {
            let release_rx = Arc::clone(&release_rx);
            let started_tx = started_tx.clone();
            pool.execute(Some("machine-slow".to_string()), move || {
                let _ = started_tx.send(());
                let _ = release_rx.lock().unwrap().recv();
            })
            .unwrap();
        }
        for _ in 0..2 {
            started_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("slow machine workers should start");
        }
        // A healthy machine still executes immediately even while machine-slow has queued jobs.
        let (fast_tx, fast_rx) = mpsc::channel::<()>();
        pool.execute(Some("machine-fast".to_string()), move || {
            let _ = fast_tx.send(());
        })
        .unwrap();
        fast_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("healthy machine must not wait behind stalled machine");
        drop(release_tx);
    }
}
