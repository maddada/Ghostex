//! Dedicated adaptive LIFO blocking thread pool for gxserver's bounded blocking sections and
//! periodic background polls.
//!
//! CDXC:Memory 2026-12-28 WHY:
//! `http_dispatch::blocking_section` previously used `tokio::task::block_in_place`, which submits
//! `spawn_blocking(run(worker))` on every call and parks idle blocking threads on Tokio's single
//! shared `Condvar`. On Linux futex and macOS `pthread_cond`, `notify_one` wakes waiters in FIFO
//! order, so steady-state HTTP and background traffic (>= N / keep_alive calls/s) rotated through
//! every thread from an earlier burst before its keep-alive expired — permanently pinning up to
//! 72 Tokio blocking threads on Linux (retaining ~1.5 GiB in per-thread `mimalloc` heaps because
//! Tokio's `on_thread_park` hook never runs on blocking threads) and 47 threads / 58 MB of stacks
//! on macOS.
//!
//! This pool combines two safeguards:
//! 1. **Adaptive two-tier concurrency**: fast CPU/SQLite bursts scale immediately to
//!    `soft_max_threads` (`available_parallelism().clamp(4, 16)`, matching SQLite's 16-connection
//!    idle pool so bursts do not open dozens of throwaway SQLite connections or fragment
//!    `mimalloc` across 64 concurrent `theap`s). If all active workers stop making progress for
//!    `OVERFLOW_STALL_DELAY` (100 ms) — e.g. re-entrant loopback HTTP handlers or slow blocking
//!    I/O — or a queued job waits `OVERFLOW_MAX_QUEUE_WAIT` (1 s), overflow threads spawn up to
//!    `hard_max_threads` (`64`), preserving full 64-way re-entrancy headroom without deadlock.
//! 2. **Strict LIFO idle wakeups + idle collection/reaping**: steady-state traffic reuses the top
//!    1-2 hot threads while excess burst threads stay undisturbed, run the allocator idle-collect
//!    hook after `IDLE_COLLECT_DELAY` (1 s), and exit after `IDLE_REAP_TIMEOUT` (5 s) so the OS
//!    unmaps their stacks and `mimalloc` abandons/reclaims their per-thread heaps.

use std::{
    collections::VecDeque,
    panic::{self, AssertUnwindSafe},
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

use tokio::sync::oneshot;

/// Hard concurrency ceiling matching `http_dispatch::MAX_BLOCKED_SECTIONS` so bursts keep full
/// 64-way headroom (including re-entrant loopback handlers; see commit `209c8622fe`).
pub(super) const MAX_POOL_THREADS: usize = 64;

/// Idle gap without any job completion while work is queued before spawning overflow threads (up
/// to `MAX_POOL_THREADS`). Keeps fast CPU/SQLite bursts bounded to `soft_max_threads` (zero
/// throwaway SQLite connections, minimal `mimalloc` heap fragmentation) while breaking re-entrant
/// loopback HTTP stalls or all-worker I/O blocks in 100 ms without deadlocking.
const OVERFLOW_STALL_DELAY: Duration = Duration::from_millis(100);
/// Upper bound on how long a queued job waits behind slow workers even if one worker keeps
/// ticking, ensuring partial slow-I/O stalls still receive overflow capacity.
const OVERFLOW_MAX_QUEUE_WAIT: Duration = Duration::from_secs(1);

/// Idle wait before a parked blocking thread runs the allocator collect hook (kept off the hot
/// burst path).
const IDLE_COLLECT_DELAY: Duration = Duration::from_secs(1);
/// Total idle time before an unused blocking thread exits and returns its stack + thread-local
/// allocator state to the OS.
const IDLE_REAP_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum interval between idle collections on a hot thread that stays busy continuously under
/// steady traffic (never sleeping for a full `IDLE_COLLECT_DELAY` at once).
const PERIODIC_COLLECT_INTERVAL: Duration = Duration::from_secs(3);

/// Optional per-thread lifecycle callbacks registered by `server/src/main.rs` (for `mimalloc`
/// threadpool hints and idle collection on Linux GNU without coupling `gxserver-core` to
/// `mimalloc`).
#[derive(Clone, Copy)]
pub struct BlockingPoolThreadHooks {
    pub on_start: fn(),
    pub on_idle: fn(),
    pub on_stop: fn(),
}

static THREAD_HOOKS: OnceLock<BlockingPoolThreadHooks> = OnceLock::new();

/// Registers allocator lifecycle hooks for `gx-blocking` worker threads before the server starts.
pub fn set_blocking_pool_thread_hooks(hooks: BlockingPoolThreadHooks) {
    let _ = THREAD_HOOKS.set(hooks);
}

fn thread_hooks() -> Option<BlockingPoolThreadHooks> {
    THREAD_HOOKS.get().copied()
}

type Job = Box<dyn FnOnce() + Send + 'static>;

enum SlotState {
    Idle,
    Job(Job),
    Exited,
}

struct WorkerSlot {
    state: Mutex<SlotState>,
    wake: Condvar,
}

impl WorkerSlot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(SlotState::Idle),
            wake: Condvar::new(),
        })
    }
}

struct PoolState {
    /// LIFO stack of currently idle workers (`pop` wakes the most-recently-used worker).
    idle: Vec<Arc<WorkerSlot>>,
    /// FIFO queue when all active workers up to `soft_max_threads` (or `hard_max_threads`) are busy.
    queue: VecDeque<Job>,
    live_threads: usize,
    /// Last time a worker completed a job or a fresh queued burst started; guards overflow spawns
    /// against triggering on healthy CPU-bound queues.
    last_progress: Instant,
}

struct LifoBlockingPool {
    soft_max_threads: usize,
    hard_max_threads: usize,
    overflow_stall_delay: Duration,
    overflow_max_queue_wait: Duration,
    idle_collect_delay: Duration,
    idle_reap_timeout: Duration,
    periodic_collect_interval: Duration,
    state: Mutex<PoolState>,
}

impl LifoBlockingPool {
    fn new(
        soft_max_threads: usize,
        hard_max_threads: usize,
        overflow_stall_delay: Duration,
        overflow_max_queue_wait: Duration,
        idle_collect_delay: Duration,
        idle_reap_timeout: Duration,
        periodic_collect_interval: Duration,
    ) -> Arc<Self> {
        let soft = soft_max_threads.max(1);
        let hard = hard_max_threads.max(soft);
        Arc::new(Self {
            soft_max_threads: soft,
            hard_max_threads: hard,
            overflow_stall_delay,
            overflow_max_queue_wait: overflow_max_queue_wait.max(overflow_stall_delay),
            idle_collect_delay,
            idle_reap_timeout: idle_reap_timeout.max(idle_collect_delay),
            periodic_collect_interval,
            state: Mutex::new(PoolState {
                idle: Vec::new(),
                queue: VecDeque::new(),
                live_threads: 0,
                last_progress: Instant::now(),
            }),
        })
    }

    /// Submits `job` to the pool. Returns `true` when `job` was queued behind `soft_max_threads`
    /// busy workers and overflow headroom (`live_threads < hard_max_threads`) remains, signalling
    /// the caller to watch for a progress stall via [`maybe_spawn_overflow`].
    fn submit(self: &Arc<Self>, job: Job) -> bool {
        let mut pool = self.state.lock().unwrap_or_else(|p| p.into_inner());
        while let Some(slot) = pool.idle.pop() {
            let mut slot_state = slot.state.lock().unwrap_or_else(|p| p.into_inner());
            if matches!(*slot_state, SlotState::Idle) {
                *slot_state = SlotState::Job(job);
                drop(slot_state);
                drop(pool);
                slot.wake.notify_one();
                return false;
            }
        }
        if pool.live_threads < self.soft_max_threads {
            pool.live_threads += 1;
            pool.last_progress = Instant::now();
            drop(pool);
            self.spawn_worker_or_fallback(job);
            return false;
        }
        if pool.queue.is_empty() {
            // Start the stall timer from when queueing actually begins, not from an earlier idle
            // period.
            pool.last_progress = Instant::now();
        }
        pool.queue.push_back(job);
        pool.live_threads < self.hard_max_threads
    }

    /// Checks whether queued work is stalled behind blocked workers and spawns one overflow worker
    /// (up to `hard_max_threads`) if so. Returns `true` when the caller can stop polling (overflow
    /// spawned, queue drained, or hard cap reached) and `false` when the pool is actively draining.
    fn maybe_spawn_overflow(self: &Arc<Self>, waited: Duration) -> bool {
        let job = {
            let mut pool = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if pool.live_threads >= self.hard_max_threads || pool.queue.is_empty() {
                return true;
            }
            if pool.last_progress.elapsed() < self.overflow_stall_delay
                && waited < self.overflow_max_queue_wait
            {
                return false;
            }
            let Some(job) = pool.queue.pop_front() else {
                return true;
            };
            // An idle worker may have appeared concurrently; hand off directly if so.
            while let Some(slot) = pool.idle.pop() {
                let mut slot_state = slot.state.lock().unwrap_or_else(|p| p.into_inner());
                if matches!(*slot_state, SlotState::Idle) {
                    *slot_state = SlotState::Job(job);
                    drop(slot_state);
                    drop(pool);
                    slot.wake.notify_one();
                    return true;
                }
            }
            pool.live_threads += 1;
            job
        };
        self.spawn_worker_or_fallback(job);
        true
    }

    fn spawn_worker_or_fallback(self: &Arc<Self>, job: Job) {
        if let Err(job) = self.spawn_worker(job) {
            let mut pool = self.state.lock().unwrap_or_else(|p| p.into_inner());
            pool.live_threads = pool.live_threads.saturating_sub(1);
            if pool.live_threads > 0 {
                pool.queue.push_back(job);
                return;
            }
            drop(pool);
            // Last resort if the OS refuses to spawn even a single blocking thread.
            let _ = panic::catch_unwind(AssertUnwindSafe(job));
        }
    }

    fn spawn_worker(self: &Arc<Self>, first_job: Job) -> Result<(), Job> {
        let pool = Arc::clone(self);
        let slot = Arc::new(Mutex::new(Some(first_job)));
        let worker_job = Arc::clone(&slot);
        let spawned = std::thread::Builder::new()
            .name("gx-blocking".to_string())
            .spawn(move || {
                let initial = worker_job
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                    .expect("initial blocking pool job present");
                pool.worker_loop(initial);
            });
        match spawned {
            Ok(_) => Ok(()),
            Err(_) => {
                let returned = slot
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                    .expect("unspawned blocking pool job present");
                Err(returned)
            }
        }
    }

    fn worker_loop(self: Arc<Self>, mut current_job: Job) {
        if let Some(hooks) = thread_hooks() {
            (hooks.on_start)();
        }
        let slot = WorkerSlot::new();
        let mut last_collect = Instant::now();
        let mut accounted_exit = false;

        struct PanicGuard {
            pool: Arc<LifoBlockingPool>,
            accounted: bool,
        }
        impl Drop for PanicGuard {
            fn drop(&mut self) {
                if !self.accounted {
                    let mut pool = self.pool.state.lock().unwrap_or_else(|p| p.into_inner());
                    pool.live_threads = pool.live_threads.saturating_sub(1);
                }
                if let Some(hooks) = thread_hooks() {
                    (hooks.on_stop)();
                }
            }
        }
        let mut guard = PanicGuard {
            pool: Arc::clone(&self),
            accounted: false,
        };

        loop {
            let _ = panic::catch_unwind(AssertUnwindSafe(current_job));

            // Fast path: drain queued burst work without parking or collecting.
            let periodic_collect;
            {
                let mut pool = self.state.lock().unwrap_or_else(|p| p.into_inner());
                pool.last_progress = Instant::now();
                if let Some(next_job) = pool.queue.pop_front() {
                    current_job = next_job;
                    continue;
                }
                periodic_collect = last_collect.elapsed() >= self.periodic_collect_interval;
                pool.idle.push(Arc::clone(&slot));
            }

            if periodic_collect {
                if let Some(hooks) = thread_hooks() {
                    (hooks.on_idle)();
                }
                last_collect = Instant::now();
            }

            let idle_started = Instant::now();
            let collect_deadline = idle_started + self.idle_collect_delay;
            let reap_deadline = idle_started + self.idle_reap_timeout;
            let mut collected_this_idle = periodic_collect;

            let next_job = loop {
                let mut slot_state = slot.state.lock().unwrap_or_else(|p| p.into_inner());
                match std::mem::replace(&mut *slot_state, SlotState::Idle) {
                    SlotState::Job(job) => break Some(job),
                    SlotState::Exited => {
                        *slot_state = SlotState::Exited;
                        break None;
                    }
                    SlotState::Idle => {}
                }

                let now = Instant::now();
                if now >= reap_deadline {
                    // Mark Exited before touching PoolState so `submit` (which locks PoolState
                    // before SlotState) never hands a job to an exiting worker.
                    *slot_state = SlotState::Exited;
                    drop(slot_state);

                    let mut pool = self.state.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(pos) = pool.idle.iter().rposition(|s| Arc::ptr_eq(s, &slot)) {
                        pool.idle.remove(pos);
                    }
                    if let Some(queued_job) = pool.queue.pop_front() {
                        drop(pool);
                        *slot.state.lock().unwrap_or_else(|p| p.into_inner()) = SlotState::Idle;
                        break Some(queued_job);
                    }
                    pool.live_threads = pool.live_threads.saturating_sub(1);
                    accounted_exit = true;
                    break None;
                }

                if !collected_this_idle && now >= collect_deadline {
                    drop(slot_state);
                    if let Some(hooks) = thread_hooks() {
                        (hooks.on_idle)();
                    }
                    last_collect = Instant::now();
                    collected_this_idle = true;
                    continue;
                }

                let target = if collected_this_idle {
                    reap_deadline
                } else {
                    collect_deadline.min(reap_deadline)
                };
                let wait_for = target.saturating_duration_since(now);
                let _ = slot
                    .wake
                    .wait_timeout(slot_state, wait_for)
                    .unwrap_or_else(|p| p.into_inner());
            };

            match next_job {
                Some(job) => current_job = job,
                None => break,
            }
        }

        guard.accounted = accounted_exit;
    }

    #[cfg(test)]
    fn live_threads(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .live_threads
    }
}

fn default_soft_max_threads() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4)
        .clamp(4, 16)
}

fn global_pool() -> &'static Arc<LifoBlockingPool> {
    static POOL: OnceLock<Arc<LifoBlockingPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        LifoBlockingPool::new(
            default_soft_max_threads(),
            MAX_POOL_THREADS,
            OVERFLOW_STALL_DELAY,
            OVERFLOW_MAX_QUEUE_WAIT,
            IDLE_COLLECT_DELAY,
            IDLE_REAP_TIMEOUT,
            PERIODIC_COLLECT_INTERVAL,
        )
    })
}

/// Runs `work` on the global LIFO blocking pool and awaits its completion without blocking a Tokio
/// async worker thread. Propagates panics identically to `tokio::task::block_in_place`.
pub(super) async fn run<R, F>(work: F) -> R
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    match run_on_result(global_pool(), work).await {
        Ok(value) => value,
        Err(payload) => panic::resume_unwind(payload),
    }
}

/// Runs periodic background blocking work on the LIFO blocking pool without consuming an HTTP
/// `blocking_section` semaphore permit. Returns `None` if `work` panicked (matching
/// `tokio::task::spawn_blocking(...).await.ok()`). Runs inline on current-thread runtimes (tests).
pub(crate) async fn blocking_background<R, F>(work: F) -> Option<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return panic::catch_unwind(AssertUnwindSafe(work)).ok();
    };
    if runtime.runtime_flavor() != tokio::runtime::RuntimeFlavor::MultiThread {
        return panic::catch_unwind(AssertUnwindSafe(work)).ok();
    }
    run_on_result(global_pool(), move || {
        let _enter = runtime.enter();
        let _off = super::http_dispatch::mark_off_worker();
        work()
    })
    .await
    .ok()
}

async fn run_on_result<R, F>(pool: &Arc<LifoBlockingPool>, work: F) -> std::thread::Result<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let (tx, mut rx) = oneshot::channel::<std::thread::Result<R>>();
    let need_overflow_watch = pool.submit(Box::new(move || {
        let outcome = panic::catch_unwind(AssertUnwindSafe(work));
        let _ = tx.send(outcome);
    }));
    let outcome = if need_overflow_watch {
        let queued_at = Instant::now();
        let poll_step = pool.overflow_stall_delay.max(Duration::from_millis(5));
        loop {
            tokio::select! {
                biased;
                res = &mut rx => break res,
                _ = tokio::time::sleep(poll_step) => {
                    if pool.maybe_spawn_overflow(queued_at.elapsed()) {
                        break rx.await;
                    }
                }
            }
        }
    } else {
        rx.await
    };
    match outcome {
        Ok(result) => result,
        Err(_) => panic!("gx-blocking worker dropped result channel without answering"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Barrier;

    async fn run_on<R, F>(pool: &Arc<LifoBlockingPool>, work: F) -> R
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        match run_on_result(pool, work).await {
            Ok(value) => value,
            Err(payload) => panic::resume_unwind(payload),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn lifo_reuses_hot_thread_and_reaps_excess_burst_threads() {
        let pool = LifoBlockingPool::new(
            8,
            16,
            Duration::from_millis(20),
            Duration::from_millis(200),
            Duration::from_millis(30),
            Duration::from_millis(120),
            Duration::from_secs(10),
        );

        // Burst: 8 concurrent jobs force 8 distinct blocking threads.
        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let pool = Arc::clone(&pool);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                run_on(&pool, move || {
                    barrier.wait();
                    std::thread::current().id()
                })
                .await
            }));
        }
        let mut burst_tids = HashSet::new();
        for handle in handles {
            burst_tids.insert(handle.await.unwrap());
        }
        assert_eq!(burst_tids.len(), 8);
        assert_eq!(pool.live_threads(), 8);

        // Steady-state sequential load faster than `idle_reap_timeout` (every 20ms for 260ms):
        // LIFO keeps reusing the top hot thread while the other 7 burst threads time out and exit.
        let mut steady_tids = HashSet::new();
        for _ in 0..13 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let tid = run_on(&pool, || std::thread::current().id()).await;
            steady_tids.insert(tid);
        }
        assert_eq!(
            steady_tids.len(),
            1,
            "LIFO steady traffic should reuse 1 hot thread, saw {steady_tids:?}"
        );
        assert!(
            pool.live_threads() <= 2,
            "excess burst threads should reap during steady traffic, still live: {}",
            pool.live_threads()
        );

        // Full idle: remaining hot thread reaps cleanly down to 0.
        tokio::time::sleep(Duration::from_millis(220)).await;
        assert_eq!(pool.live_threads(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn fast_burst_stays_within_soft_cap_while_draining() {
        let pool = LifoBlockingPool::new(
            4,
            16,
            Duration::from_millis(100),
            Duration::from_secs(1),
            Duration::from_millis(50),
            Duration::from_millis(200),
            Duration::from_secs(10),
        );

        let mut handles = Vec::new();
        for _ in 0..32 {
            let pool = Arc::clone(&pool);
            handles.push(tokio::spawn(async move {
                run_on(&pool, || {
                    std::thread::sleep(Duration::from_millis(3));
                    std::thread::current().id()
                })
                .await
            }));
        }
        let mut tids = HashSet::new();
        for handle in handles {
            tids.insert(handle.await.unwrap());
        }
        assert!(
            tids.len() <= 4,
            "fast draining burst should stay within soft_max_threads=4, saw {} threads",
            tids.len()
        );
        assert!(pool.live_threads() <= 4);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn overflow_spawns_past_soft_cap_to_prevent_reentrant_deadlock() {
        let pool = LifoBlockingPool::new(
            2,
            8,
            Duration::from_millis(15),
            Duration::from_millis(200),
            Duration::from_millis(30),
            Duration::from_millis(120),
            Duration::from_secs(10),
        );

        // 6 tasks all block on a 6-party barrier: exceeds soft_max_threads=2, so overflow threads
        // must spawn after 15ms to break the stall and reach the barrier.
        let barrier = Arc::new(Barrier::new(6));
        let mut handles = Vec::new();
        for _ in 0..6 {
            let pool = Arc::clone(&pool);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                run_on(&pool, move || {
                    barrier.wait();
                    std::thread::current().id()
                })
                .await
            }));
        }
        let mut tids = HashSet::new();
        for handle in handles {
            tids.insert(handle.await.unwrap());
        }
        assert_eq!(tids.len(), 6);

        // Overflow threads reap cleanly once idle.
        tokio::time::sleep(Duration::from_millis(220)).await;
        assert_eq!(pool.live_threads(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn panic_propagates_without_leaking_worker_capacity() {
        let pool = LifoBlockingPool::new(
            1,
            1,
            Duration::from_millis(10),
            Duration::from_millis(100),
            Duration::from_millis(20),
            Duration::from_millis(200),
            Duration::from_secs(10),
        );
        let pool_for_panic = Arc::clone(&pool);
        let panicked =
            tokio::spawn(
                async move { run_on(&pool_for_panic, || -> usize { panic!("boom") }).await },
            )
            .await;
        assert!(panicked.is_err());

        // The single pool thread remains usable after catching the panic.
        let answer = run_on(&pool, || 42usize).await;
        assert_eq!(answer, 42);
    }
}
