/// Rust global allocator: mimalloc on Linux, system allocator elsewhere.
///
/// CDXC:Memory 2026-12-16 WHY: Even with `M_ARENA_MAX = 4` (2026-12-08), glibc's ptmalloc2 lets
/// each non-main arena grow multiple 64 MiB sub-heaps under burst load and never returns freed
/// interior pages to the OS (`MADV_DONTNEED`), leaving a long-lived 32-core Linux gxserver at
/// ~1 GiB RSS across 10+ 64 MiB anonymous mappings. Using `mimalloc` (without `override`, with
/// `no_thp`) for Rust allocations on Linux GNU lets unused pages purge back to the OS while C
/// libraries (bundled `libsqlite3`, `rquickjs`) stay on glibc malloc, capped separately by
/// `cap_malloc_arenas()`.
///
/// CDXC:Memory 2026-12-17 WHY: macOS stays on system `libmalloc`: live Mac16 (`aarch64-apple-darwin`)
/// `vmmap` + `footprint` on rebuild-787 (`202c5e0dac`) proved mimalloc v3 regressed `phys_footprint`
/// from 320 MB to 805-817 MB (+485 MB / +152%) and RSS from 739 MB to 1,145-1,158 MB (+406 MB /
/// +55%), because mimalloc's coarse 64 KiB / 512 KiB per-thread `mi_theap_t` pages pin 685-701 MB
/// dirty across 47 active `block_in_place` Tokio threads without Apple Silicon 16 KiB sub-page
/// reclamation (vs. 220 MB dirty / 325 MB reclaimable on system `libmalloc`). macOS and Windows
/// stay on `System`.
///
/// CDXC:Memory 2026-12-30 WHY: the published Linux server is a static musl build, and threads wait
/// for each other in musl's allocator. On 2026-12-29 published 15.0.2 stopped answering with about
/// 75 running agents: 100 callers got 4 calls/s, against 92 from the same source with mimalloc.
#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(target_os = "linux")]
mod allocator_tuning {
    use std::cell::Cell;
    use std::ffi::{c_int, c_long};
    use std::time::{Duration, Instant};

    // Option ordinals from mimalloc v3 (`libmimalloc-sys` 0.1.49 `v3/include/mimalloc.h`).
    // Guarded by `mi_version() / 10_000 == 3` (`MI_MALLOC_VERSION` encodes major * 10_000 +
    // minor * 100 + patch, e.g. 30302) so a future major mimalloc bump cannot mis-index them.
    const MI_OPTION_PURGE_DELAY: c_int = 15;
    const MI_OPTION_PAGE_RECLAIM_ON_FREE: c_int = 35;
    const MI_OPTION_PAGE_FULL_RETAIN: c_int = 36;
    #[cfg(target_env = "gnu")]
    const MI_OPTION_ALLOW_THP: c_int = 43;

    extern "C" {
        fn mi_version() -> c_int;
        fn mi_option_set_default(option: c_int, value: c_long);
        fn mi_collect(force: bool);
        fn mi_thread_set_in_threadpool();
    }

    thread_local! {
        static LAST_COLLECT: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    /// Configures mimalloc v3 defaults before worker threads start while still letting explicit
    /// `MIMALLOC_*` environment variables win (`mi_option_set_default` leaves initialized options
    /// untouched).
    ///
    /// CDXC:Memory 2026-12-28 WHY:
    /// Supersedes the 2026-12-16 tuning (`page_reclaim_on_free = 1`, no threadpool hint, `no_thp`
    /// feature alone). Live Linux profiling (W106/W107) and mimalloc v3 source inspection showed:
    /// (1) `page_reclaim_on_free = 1` without `mi_thread_set_in_threadpool()` caused ~680K
    /// cross-thread page reclaims per 20 s burst, adopting abandoned pages into live thread heaps
    /// instead of freeing them on last free; setting `page_reclaim_on_free = 0` and marking every
    /// Tokio and `gx-blocking` thread via `mi_thread_set_in_threadpool()` lets abandoned pages free
    /// immediately back to the arena.
    /// (2) `libmimalloc-sys` 0.1.49's `no_thp` feature defines `MI_NO_THP=1` rather than
    /// `MI_DEFAULT_ALLOW_THP=0`, so `_mi_prim_mem_init` skipped `prctl(PR_SET_THP_DISABLE, 1)`.
    /// Explicitly setting `allow_thp = 0` and calling `PR_SET_THP_DISABLE` prevents khugepaged from
    /// collapsing 64 KiB slices into 2 MiB THPs on Linux hosts with `THP=always`.
    /// (3) `purge_delay = 1000` ms (mimalloc v3's upstream default, replacing the earlier `10` ms
    /// override) + `page_full_retain = 0` paired with non-forced `mi_collect(false)` on worker
    /// park, blocking-pool idle, and thread exit. Live `m7-arch` profiling (W111) and cloud-box
    /// benchmarks showed `purge_delay = 10` ms + `mi_collect(true)` (which bypasses `purge_delay`
    /// and forces process-wide `MADV_DONTNEED` across every arena) caused 43k-72k `minflt/s`,
    /// `lock_mm_and_find_vma` kernel contention, and 44-52 GiB of purge/re-fault churn under
    /// active load. `mi_collect(false)` still drains cross-thread frees and frees empty pages
    /// while respecting `purge_delay`, so active slices are reused without page faults and
    /// truly-idle slices purge cleanly back to the OS once unused for 1 s.
    pub(super) fn configure_mimalloc() {
        // SAFETY: `mi_version`, `mi_option_set_default`, and `prctl` are called once at process
        // startup before worker threads exist.
        unsafe {
            if mi_version() / 10_000 == 3 {
                mi_option_set_default(MI_OPTION_PURGE_DELAY, 1000);
                mi_option_set_default(MI_OPTION_PAGE_RECLAIM_ON_FREE, 0);
                mi_option_set_default(MI_OPTION_PAGE_FULL_RETAIN, 0);
                #[cfg(target_env = "gnu")]
                mi_option_set_default(MI_OPTION_ALLOW_THP, 0);
            }
            // CDXC:Memory 2026-12-30 WHY: not in the published musl build. The switch is inherited
            // by every program in a terminal, also by those that ask for huge pages (QEMU, Java).
            // mimalloc makes the same call when its option is 0, so that stays unset there too.
            #[cfg(target_env = "gnu")]
            if std::env::var_os("MIMALLOC_ALLOW_THP").is_none() {
                let _ = libc::prctl(libc::PR_SET_THP_DISABLE, 1, 0, 0, 0);
            }
        }
    }

    /// musl has no `malloc_trim`.
    #[cfg(not(target_env = "gnu"))]
    fn maybe_trim_glibc_heap(_now: Instant) {}

    #[cfg(target_env = "gnu")]
    fn maybe_trim_glibc_heap(now: Instant) {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::OnceLock;

        const GLIBC_TRIM_INTERVAL_SECS: u64 = 10;
        static START: OnceLock<Instant> = OnceLock::new();
        static LAST_TRIM_SECS: AtomicU64 = AtomicU64::new(0);

        let elapsed_secs = now
            .saturating_duration_since(*START.get_or_init(|| now))
            .as_secs();
        let last = LAST_TRIM_SECS.load(Ordering::Relaxed);
        if elapsed_secs.saturating_sub(last) >= GLIBC_TRIM_INTERVAL_SECS
            && LAST_TRIM_SECS
                .compare_exchange(last, elapsed_secs, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
        {
            // SAFETY: `malloc_trim(0)` is thread-safe in glibc and releases unused pages from C
            // library allocations (bundled `libsqlite3`, `rquickjs`) back to the OS.
            unsafe {
                libc::malloc_trim(0);
            }
        }
    }

    /// Tells mimalloc v3 that the current Tokio or `gx-blocking` thread belongs to a thread pool
    /// so it avoids hoarding reclaimed abandoned pages while parked.
    pub(super) fn on_thread_start() {
        // SAFETY: `mi_thread_set_in_threadpool` operates on the current thread's mimalloc TLD.
        unsafe {
            mi_thread_set_in_threadpool();
        }
    }

    /// Collects the exiting pool thread's heap without forcing process-wide arena purges on slices
    /// still active on other threads (`_mi_thread_done` then abandons any remaining live pages).
    pub(super) fn on_thread_stop() {
        // SAFETY: `mi_collect(false)` operates on the current thread's mimalloc heap and purges
        // only arena slices whose `purge_delay` has already expired.
        unsafe {
            mi_collect(false);
        }
        maybe_trim_glibc_heap(Instant::now());
    }

    /// Reclaims cross-thread freed blocks and purges expired mimalloc slices when a `gx-blocking`
    /// thread transitions to idle (already gated by the pool's idle delay / periodic interval).
    pub(super) fn collect_on_blocking_idle() {
        // SAFETY: `mi_collect(false)` operates on the current thread's mimalloc heap and respects
        // `purge_delay` so active threads do not suffer `MADV_DONTNEED` / minor-fault churn.
        unsafe {
            mi_collect(false);
        }
        maybe_trim_glibc_heap(Instant::now());
    }

    /// Reclaims cross-thread freed blocks and purges expired mimalloc slices when a Tokio worker
    /// thread parks, throttled per thread so burst throughput stays uncontended.
    pub(super) fn collect_on_thread_park() {
        const COLLECT_INTERVAL: Duration = Duration::from_secs(2);
        let now = Instant::now();
        let should_collect = LAST_COLLECT.with(|last| match last.get() {
            Some(prev) if now.saturating_duration_since(prev) < COLLECT_INTERVAL => false,
            _ => {
                last.set(Some(now));
                true
            }
        });
        if should_collect {
            // SAFETY: `mi_collect(false)` operates on the current thread's mimalloc heap and
            // purges only arena slices whose `purge_delay` has expired.
            unsafe {
                mi_collect(false);
            }
            maybe_trim_glibc_heap(now);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod allocator_tuning {
    pub(super) fn configure_mimalloc() {}
    pub(super) fn on_thread_start() {}
    pub(super) fn on_thread_stop() {}
    pub(super) fn collect_on_blocking_idle() {}
    pub(super) fn collect_on_thread_park() {}
}

/// Caps glibc's malloc arenas before any thread starts so C libraries (bundled `libsqlite3`,
/// `rquickjs`) do not spawn 64 MiB per-thread arenas while Rust allocations use mimalloc.
///
/// `MALLOC_ARENA_MAX` in the environment still wins, for tuning without a rebuild.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn cap_malloc_arenas() {
    const GXSERVER_MALLOC_ARENAS: libc::c_int = 2;
    if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
        // SAFETY: mallopt only changes glibc's allocator settings; called once, before other threads exist.
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, GXSERVER_MALLOC_ARENAS);
        }
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn cap_malloc_arenas() {}

/// Parses an optional positive integer environment override, clamping to `[min, max]`.
fn env_usize_clamped(name: &str, min: usize, max: usize) -> Option<usize> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
        .map(|value| value.clamp(min, max))
}

fn main() {
    cap_malloc_arenas();
    allocator_tuning::configure_mimalloc();
    // A worker's `codex`, whose arguments are Codex's own (codex_workers/exec.rs).
    if let Some(code) = gxserver::codex_workers::run_if_requested() {
        std::process::exit(code);
    }
    // Before the CLI check: the `ghostex` link and gxserver are one program, and the child must
    // start with nothing else running (server/src/ghostex_apps/icon.rs).
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(gxserver::DRAW_ICON_COMMAND))
    {
        std::process::exit(gxserver::run_draw_icon_child());
    }
    // A compaction waiting for the summary under way (acp/claude_in_place_compaction.rs).
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(gxserver::QUICK_COMPACT_WAIT_COMMAND))
    {
        std::process::exit(gxserver::run_quick_compact_wait_child());
    }
    // One look at a session's console, for which this process leaves its own (server/src/zmx/shell_prompt_windows.rs).
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(gxserver::CONSOLE_AT_PROMPT_COMMAND))
    {
        std::process::exit(gxserver::run_console_at_prompt_child());
    }
    // An update or uninstall asks for the programs of running sessions (packages/paths/src/windows_running_programs.rs).
    #[cfg(windows)]
    {
        use ghostex_paths::windows_running_programs::{run_command, SESSION_PROGRAMS_COMMAND};
        if std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new(SESSION_PROGRAMS_COMMAND))
        {
            std::process::exit(run_command(std::env::args_os().skip(2)));
        }
    }
    if invoked_as_cli() {
        // A terminal may already exist when a long-lived child starts. Once through this gate
        // the process itself is visible to the updater's snapshot.
        #[cfg(windows)]
        {
            let mut args = std::env::args_os().skip(1);
            let command = args.next();
            let persistent = match command.as_deref().and_then(|s| s.to_str()) {
                Some("acp-host") => true,
                Some("connectors" | "tools") => args.next().is_some_and(|s| s == "mcp"),
                _ => false,
            };
            if persistent {
                if let Err(reason) = ghostex_paths::windows_running_programs::starting_session() {
                    eprintln!("{reason}");
                    std::process::exit(1);
                }
            }
        }
        std::process::exit(gxserver::ghostex_cli::run());
    }
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `gxserver --no-analytics`: the analytics launch option (telemetry/gate.rs). It becomes the
    // environment variable here, before any thread starts, so a background start's child inherits it.
    let flag_count = args.len();
    args.retain(|arg| arg != gxserver::telemetry::gate::NO_ANALYTICS_FLAG);
    if args.len() != flag_count {
        // Single-threaded here: the runtime and every other thread start below.
        std::env::set_var(gxserver::telemetry::gate::TELEMETRY_DISABLED_ENV, "1");
    }
    if let Some(result) = gxserver::cli::run_hook_command(&args) {
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    // Before the runtime starts any thread: PATH is process-wide state.
    gxserver::prepare_process_environment();
    raise_open_file_limit();
    let is_daemon = matches!(
        args.first().map(String::as_str),
        None | Some("--foreground")
    );
    let runtime = if is_daemon {
        gxserver::server::set_blocking_pool_thread_hooks(
            gxserver::server::BlockingPoolThreadHooks {
                on_start: allocator_tuning::on_thread_start,
                on_idle: allocator_tuning::collect_on_blocking_idle,
                on_stop: allocator_tuning::on_thread_stop,
            },
        );
        let workers = env_usize_clamped("GXSERVER_TOKIO_WORKERS", 2, 64).unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|count| count.get())
                .unwrap_or(4)
                .clamp(4, 12)
        });
        let max_blocking_threads =
            env_usize_clamped("GXSERVER_TOKIO_MAX_BLOCKING_THREADS", 16, 512).unwrap_or(48);
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            // Long-lived PTY I/O lives on dedicated threads (`terminal_ws.rs`) and bounded HTTP/DB
            // sections run on the LIFO `gx-blocking` pool (`blocking_pool.rs`), so Tokio's FIFO
            // blocking pool only serves `spawn_blocking` tasks (git/zmx/fs/background ticks); a
            // 3 s keep-alive lets burst threads reap instead of staying pinned by low-rate polls.
            .max_blocking_threads(max_blocking_threads)
            .thread_keep_alive(std::time::Duration::from_secs(3))
            .on_thread_start(allocator_tuning::on_thread_start)
            .on_thread_park(allocator_tuning::collect_on_thread_park)
            .on_thread_stop(allocator_tuning::on_thread_stop)
            .enable_all()
            .build()
            .expect("start the gxserver runtime")
    } else {
        tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(4)
            .enable_all()
            .build()
            .expect("start the gxserver command runtime")
    };
    runtime.block_on(async {
        if let Err(error) = gxserver::cli::run(args).await {
            // With its causes ("read gxserver config: Permission denied"): the desktop app quotes this line when gxserver stops right after starting.
            eprintln!("{error:#}");
            std::process::exit(1);
        }
    });
    // Dropping the runtime waits for every blocking task without limit, and one stuck on a hung child or drive kept finished processes alive for hours.
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
}

/// CDXC:Release 2026-10-23 DECISION:
/// The user chose to ship gxserver and the `ghostex` CLI as one program on every OS ("literally combine the 2 executables into 1 executable on all oses to trim duplicate stuff") to shrink the downloads: the CLI was a second copy of mostly the same code (SQLite, networking, the shared server modules). Measured 2026-10-23: the DMG shrinks by about 2 MB, the Linux server package by 4.2 MB and the Windows installer by about 3 MB, and every install by 6 to 8 MB. A CLI call starts about 0.35 ms slower on macOS and about 2 ms slower on Windows. `ghostex` and `gx` are links to gxserver, and the name the program was started with picks the CLI. The Windows installer package cannot hold links, so the desktop app makes `ghostex.exe` a hard link to gxserver.exe itself (apps/desktop/src/windows_cli_link.rs).
/// SEE-ALSO: `current_cli_executable` in server/src/ghostex_cli/launchers.rs, `gpui_is_package_cli_link_target` in apps/desktop/src/app/helpers/os_cli/cli_install.rs, build-macos-app.sh and prepare-macos-runtime.sh (macOS bundle), server/package-remote-linux.mjs (Linux package), tooling/xtask/src/start_server.rs, apps/desktop/src/windows_cli_link.rs and tooling/install-windows-gpui.ps1 (Windows).
#[cfg(unix)]
fn invoked_as_cli() -> bool {
    std::env::args_os()
        .next()
        .as_deref()
        .map(std::path::Path::new)
        .and_then(std::path::Path::file_name)
        .is_some_and(|name| name == "ghostex" || name == "gx")
}

/// Windows file names ignore case and argv[0] may leave out `.exe`, so the CLI is told apart by the stem of the running executable's path, which keeps the name it was started under.
#[cfg(windows)]
fn invoked_as_cli() -> bool {
    std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(std::path::Path::file_stem)
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|stem| stem.eq_ignore_ascii_case("ghostex") || stem.eq_ignore_ascii_case("gx"))
}

/// CDXC:ServerDaemon 2026-11-05 WHY:
/// launchd starts gxserver with a soft limit of 256 open files. A daemon that holds every client's
/// connections, its database, transcript reads and the pipes of every process it starts ran out of
/// them on 2026-11-05 (rebuild 111, a folder watch that held descriptors): from then on no git, zmx
/// or `security` could start and the clients' requests piled up. The soft limit is raised to the
/// hard limit, at most 8,192, so a leak shows as slow growth instead of every process start failing.
#[cfg(unix)]
fn raise_open_file_limit() {
    const WANTED: libc::rlim_t = 8192;
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit and setrlimit only read and write `limit`.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 || limit.rlim_cur >= WANTED {
            return;
        }
        limit.rlim_cur = WANTED.min(limit.rlim_max);
        let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
    }
}

#[cfg(not(unix))]
fn raise_open_file_limit() {}
