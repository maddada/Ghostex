//! Tie a Native host's agent child (Claude, Codex, generic ACP) to the host's own life across
//! macOS, Linux, and Windows, and ensure a dead host's child process group is gone before
//! self-heal resumes the same conversation.
//!
//! CDXC:AgentProviders 2026-11-24 WHY:
//! The host's own SIGTERM/SIGHUP/SIGINT handler stops its child, but a host that dies hard
//! (`SIGKILL`, panic abort, OOM, `TerminateProcess`) left the agent CLI running mid-turn: after
//! self-heal resumed that same conversation in a new host, the orphan kept running tools and
//! wrote into the thread so two agents shared one conversation.
//!
//! Defense in depth by platform:
//! - Unix (macOS + Linux): every agent child starts in its own session and process group
//!   (`setsid()`, so `pgid == child_pid` and it has no controlling terminal), and the host records
//!   `(host_pid, host_start, child_pid, child_pgid, child_start, session_ref)` under
//!   `runtime_dir/acp-children/`.
//! - Linux: `PR_SET_PDEATHSIG(SIGTERM)` signals the child immediately when the host dies.
//! - macOS: no `PR_SET_PDEATHSIG` exists, so the host spawns a lightweight kernel-idle watcher
//!   (`ghostex acp-child-watch`) that blocks in `kqueue(EVFILT_PROC, NOTE_EXIT)` on both
//!   `host_pid` and `child_pid`. On `host_pid` exit it verifies the target group by kernel start
//!   time and pgid (never by name), sends `SIGTERM`, and escalates to `SIGKILL` after a short
//!   grace period.
//! - Windows: each spawned child joins a per-child Job Object with
//!   `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` held by `ChildLifetime`; when the host dies or drops
//!   the guard, the kernel terminates the child and its descendants.
//! - Self-heal barrier (macOS + Linux): before `/api/wakeSession` resumes a session whose host
//!   died, `ensure_dead_host_child_stopped` reads the recorded group, verifies `host_pid` is dead
//!   and any survivor provably belongs to that dead host's child group (by start time, pgid, and
//!   parent/session lineage, never by name), terminates it if still alive, and refuses to resume
//!   until the old child is gone.

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
use serde::{Deserialize, Serialize};

use super::host::GxserverEndpoint;
use crate::paths::GxserverPaths;

/// Session identity used to persist the host/child process-group record for self-heal cleanup.
#[derive(Clone, Debug)]
pub(super) struct ChildRecordTarget {
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) project_id: String,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) session_id: String,
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) session_ref: String,
}

impl ChildRecordTarget {
    pub(super) fn from_endpoint(endpoint: &GxserverEndpoint) -> Self {
        Self {
            project_id: endpoint.project_id.clone(),
            session_id: endpoint.session_id.clone(),
            session_ref: endpoint.session_ref.clone(),
        }
    }
}

/// Configure `command` before spawning an agent child inside `acp-host`.
///
/// On Unix, places the child in its own session and process group (`pgid == child_pid`) so clean
/// shutdown, the macOS watcher, and the self-heal barrier can stop the child and its descendants
/// without touching the host or zmx shell. On Linux, also sets `PR_SET_PDEATHSIG(SIGTERM)` so the
/// kernel signals the child immediately if the host dies hard (call only on the thread that lives
/// as long as the host, i.e. each driver's main loop).
///
/// CDXC:AgentProviders 2026-11-25 WHY: The child gets a new session (`setsid()`), not only a new process group (`setpgid(0, 0)`, 12.0.0 to 12.1.1). A group of its own that still has the session's terminal is a background group there, so the first descendant that touches the terminal (a zsh script using `read -d` run as an MCP headers helper, a password prompt on `/dev/tty`) gets SIGTTOU or SIGTTIN and the kernel stops the whole group, the agent included: it never answers `initialize`, the host times out and self-heal restarts it in a loop. The child's stdin, stdout and stderr are pipes, so it needs no terminal; without one those opens fail instead of freezing it.
pub(super) fn end_with_host(command: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        #[cfg(target_os = "linux")]
        let host_pid = std::process::id() as libc::pid_t;
        // SAFETY: the closure only makes async-signal-safe syscalls (setsid, prctl, getppid, _exit).
        unsafe {
            command.pre_exec(move || {
                // A freshly forked child is never a process-group leader, so `setsid` cannot fail
                // with EPERM here; it makes the child the leader of a new session and group.
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                #[cfg(target_os = "linux")]
                {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // The host died between fork and prctl: nothing will signal us, so stop now.
                    if libc::getppid() != host_pid {
                        libc::_exit(143);
                    }
                }
                Ok(())
            });
        }
    }
    command
}

/// Owns the per-child lifetime resources for one spawned agent subprocess:
/// - macOS: the `kqueue` sibling watcher (`ghostex acp-child-watch`) and the persisted pgid record.
/// - Linux: the persisted pgid record for the self-heal barrier.
/// - Windows: the `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object handle.
///
/// Dropping or calling `cleanup()` disarms the watcher/record/job cleanly during normal shutdown,
/// child restart, or switch-to-terminal. On `SIGKILL`/crash/abort, `Drop` does not run, so the
/// macOS watcher, Windows Job Object, and self-heal barrier take over.
pub(super) struct ChildLifetime {
    #[cfg(target_os = "macos")]
    watcher: Option<macos_watcher::WatcherHandle>,
    #[cfg(unix)]
    record: Option<ChildRecordGuard>,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl ChildLifetime {
    /// Attach platform lifetime protection to a freshly spawned agent `child`.
    pub(super) fn attach(child: &Child, target: Option<&ChildRecordTarget>) -> Self {
        #[cfg(unix)]
        {
            let child_pid = child.id();
            let host_pid = std::process::id();
            let host_start = unix_impl::process_start_id(host_pid);
            let child_start = unix_impl::process_start_id(child_pid);

            let record = match (target, host_start, child_start) {
                (Some(t), Some(hs), Some(cs)) => {
                    let paths = crate::paths::get_gxserver_paths(None);
                    unix_impl::write_child_record(
                        &paths,
                        t,
                        unix_impl::AcpChildRecord {
                            host_pid,
                            host_start: hs,
                            child_pid,
                            child_pgid: child_pid,
                            child_start: cs,
                            session_ref: Some(t.session_ref.clone()),
                        },
                    )
                }
                _ => None,
            };

            #[cfg(target_os = "macos")]
            let watcher = child_start.and_then(|cs| {
                macos_watcher::attach(
                    host_pid,
                    host_start,
                    child_pid,
                    cs,
                    target.map(|t| t.session_ref.as_str()),
                )
            });

            Self {
                #[cfg(target_os = "macos")]
                watcher,
                record,
            }
        }
        #[cfg(windows)]
        {
            let _ = target;
            Self {
                job: windows_impl::attach_kill_on_close_job(child),
            }
        }
        #[cfg(all(not(unix), not(windows)))]
        {
            let _ = (child, target);
            Self {}
        }
    }

    /// Clean up watcher, pgid record, and job handle after the child has been stopped.
    pub(super) fn cleanup(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(watcher) = self.watcher.take() {
            watcher.disarm();
        }
        #[cfg(unix)]
        if let Some(record) = self.record.take() {
            record.remove();
        }
        #[cfg(windows)]
        {
            self.job = None;
        }
    }
}

impl Drop for ChildLifetime {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// Force-kill an agent child and (on Unix) its dedicated process group when graceful stdin-close
/// shutdown timed out.
pub(super) fn force_kill_child(child: &mut Child) {
    #[cfg(unix)]
    {
        let cpid = child.id() as libc::pid_t;
        if cpid > 1 {
            // SAFETY: `child` was spawned with `setsid()` and is not yet reaped by us, so
            // `-cpid` is still its dedicated process group.
            unsafe {
                let _ = libc::kill(-cpid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Signal and reap the agent child's process group from `acp-host`'s termination signal thread
/// (`SIGTERM` -> wait up to 1s -> `SIGKILL`), and remove the session's pgid record if present.
#[cfg(unix)]
pub(super) fn terminate_child_on_host_signal(pid: u32, target: Option<&ChildRecordTarget>) {
    if pid > 1 {
        let cpid = pid as libc::pid_t;
        unsafe {
            if libc::kill(-cpid, libc::SIGTERM) != 0 {
                let _ = libc::kill(cpid, libc::SIGTERM);
            }
        }
        let mut reaped = false;
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            let waited = unsafe { libc::waitpid(cpid, std::ptr::null_mut(), libc::WNOHANG) };
            if waited > 0
                || (waited < 0
                    && std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR))
            {
                reaped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        unsafe {
            if !reaped {
                let _ = libc::kill(-cpid, libc::SIGKILL);
                let _ = libc::kill(cpid, libc::SIGKILL);
                let _ = libc::waitpid(cpid, std::ptr::null_mut(), libc::WNOHANG);
            } else {
                // Clean up any lingering descendants in the child's own process group.
                let _ = libc::kill(-cpid, libc::SIGKILL);
            }
        }
    }
    if let Some(t) = target {
        let paths = crate::paths::get_gxserver_paths(None);
        unix_impl::remove_record_if_host_matches(&paths, &t.project_id, &t.session_id, pid);
    }
}

/// Self-heal barrier: before starting a new `acp-host` on `(project_id, session_id)`, verify that
/// any previously recorded dead host's agent child process group has completely exited (terminating
/// verified members if still alive). Returns `Err` only if verified old processes remain alive
/// after `SIGKILL`, preventing two agents from writing into the same conversation.
pub(crate) fn ensure_dead_host_child_stopped(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> Result<(), String> {
    #[cfg(unix)]
    {
        unix_impl::ensure_dead_host_child_stopped(paths, project_id, session_id)
    }
    #[cfg(not(unix))]
    {
        let _ = (paths, project_id, session_id);
        Ok(())
    }
}

/// Entry point for the internal macOS watcher subcommand `ghostex acp-child-watch`.
pub fn run_watcher_command(args: &[String]) -> i32 {
    #[cfg(target_os = "macos")]
    {
        macos_watcher::run(args)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = args;
        0
    }
}

#[cfg(unix)]
struct ChildRecordGuard {
    path: PathBuf,
    host_pid: u32,
    child_pid: u32,
}

#[cfg(unix)]
impl ChildRecordGuard {
    fn remove(self) {
        unix_impl::remove_record_if_matches(&self.path, self.host_pid, self.child_pid);
    }
}

#[cfg(unix)]
mod unix_impl {
    use super::*;

    const ACP_CHILDREN_DIR: &str = "acp-children";
    const SELF_HEAL_SIGTERM_GRACE: Duration = Duration::from_secs(2);
    const SELF_HEAL_SIGKILL_WAIT: Duration = Duration::from_secs(2);
    const POLL_STEP: Duration = Duration::from_millis(50);

    #[cfg(target_os = "macos")]
    pub(super) type ProcessStartId = (u64, u64);

    #[cfg(not(target_os = "macos"))]
    pub(super) type ProcessStartId = u64;

    #[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "camelCase")]
    pub(super) struct AcpChildRecord {
        pub(super) host_pid: u32,
        pub(super) host_start: ProcessStartId,
        pub(super) child_pid: u32,
        pub(super) child_pgid: u32,
        pub(super) child_start: ProcessStartId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(super) session_ref: Option<String>,
    }

    #[derive(Clone, Debug)]
    pub(super) struct LiveProcInfo {
        pub(super) ppid: u32,
        pub(super) pgid: u32,
        pub(super) uid: u32,
        pub(super) start: ProcessStartId,
        pub(super) zombie: bool,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum VerifiedTarget {
        /// None of the dead host's children remain alive (or the pid was recycled).
        Gone,
        /// `child_pid` is still alive with matching kernel start time and leads `pgid`.
        Group(u32),
        /// Specific kernel-verified PIDs belonging to the dead host's child tree.
        Pids(Vec<u32>),
    }

    fn sanitize_filename_segment(raw: &str) -> String {
        raw.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }

    pub(super) fn record_path(
        paths: &GxserverPaths,
        project_id: &str,
        session_id: &str,
    ) -> PathBuf {
        let p = sanitize_filename_segment(project_id);
        let s = sanitize_filename_segment(session_id);
        paths
            .runtime_dir
            .join(ACP_CHILDREN_DIR)
            .join(format!("{p}-{s}.json"))
    }

    pub(super) fn write_child_record(
        paths: &GxserverPaths,
        target: &ChildRecordTarget,
        record: AcpChildRecord,
    ) -> Option<ChildRecordGuard> {
        let path = record_path(paths, &target.project_id, &target.session_id);
        let dir = path.parent()?;
        fs::create_dir_all(dir).ok()?;
        let payload = serde_json::to_vec(&record).ok()?;
        let tmp = dir.join(format!(
            ".{}-{}-{}.tmp",
            sanitize_filename_segment(&target.project_id),
            sanitize_filename_segment(&target.session_id),
            std::process::id()
        ));
        fs::write(&tmp, &payload).ok()?;
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
            return None;
        }
        Some(ChildRecordGuard {
            path,
            host_pid: record.host_pid,
            child_pid: record.child_pid,
        })
    }

    fn read_record(path: &Path) -> Option<AcpChildRecord> {
        let raw = fs::read(path).ok()?;
        serde_json::from_slice(&raw).ok()
    }

    pub(super) fn remove_record_if_matches(path: &Path, host_pid: u32, child_pid: u32) {
        if let Some(existing) = read_record(path) {
            if existing.host_pid == host_pid && existing.child_pid == child_pid {
                let _ = fs::remove_file(path);
            }
        }
    }

    pub(super) fn remove_record_if_host_matches(
        paths: &GxserverPaths,
        project_id: &str,
        session_id: &str,
        child_pid: u32,
    ) {
        let path = record_path(paths, project_id, session_id);
        remove_record_if_matches(&path, std::process::id(), child_pid);
    }

    /// Inspect the kernel process table to determine which processes still provably belong to
    /// `(child_pid, child_pgid, child_start)` after its host died. Never matches by process name.
    pub(super) fn resolve_verified_targets(
        host_pid: u32,
        child_pid: u32,
        child_pgid: u32,
        child_start: ProcessStartId,
        session_ref: Option<&str>,
        require_strong_orphan_proof: bool,
    ) -> VerifiedTarget {
        if child_pid <= 1 || child_pgid <= 1 {
            return VerifiedTarget::Gone;
        }
        let my_uid = unsafe { libc::geteuid() };
        let my_pid = std::process::id();

        if let Some(info) = proc_info(child_pid) {
            // If `child_pid` now has a different start time, the OS recycled the PID. POSIX
            // forbids reusing a PID while any member of PGID `child_pid` exists, so the old
            // child and its entire old process group are already gone.
            if info.start != child_start || info.uid != my_uid {
                return VerifiedTarget::Gone;
            }
            if !info.zombie {
                if info.pgid == child_pgid {
                    return VerifiedTarget::Group(child_pgid);
                }
                return VerifiedTarget::Pids(vec![child_pid]);
            }
            // `child_pid` is already a zombie with matching start time: fall through to check if
            // any live descendants remain in `child_pgid`.
        }

        // `child_pid` itself has exited (or is a zombie). Check for surviving descendants in
        // `child_pgid` owned by our UID that started at or after `child_start`.
        let mut pids = Vec::new();
        for pid in list_all_pids() {
            if pid <= 1 || pid == my_pid || pid == host_pid || pid == child_pid {
                continue;
            }
            let Some(info) = proc_info(pid) else {
                continue;
            };
            if info.zombie || info.uid != my_uid || info.pgid != child_pgid {
                continue;
            }
            if info.start < child_start {
                continue;
            }
            if require_strong_orphan_proof {
                let parent_matches = info.ppid == child_pid || info.ppid == host_pid;
                let env_matches = session_ref.is_some_and(|expected| {
                    read_process_env_var(pid, "GHOSTEX_GLOBAL_SESSION_REF").as_deref()
                        == Some(expected)
                });
                if !parent_matches && !env_matches {
                    continue;
                }
            } else if let Some(expected) = session_ref {
                // When we can read the candidate's environment, refuse if it belongs to a
                // different Ghostex session.
                if let Some(actual) = read_process_env_var(pid, "GHOSTEX_GLOBAL_SESSION_REF") {
                    if actual != expected {
                        continue;
                    }
                }
            }
            pids.push(pid);
        }
        if pids.is_empty() {
            VerifiedTarget::Gone
        } else {
            VerifiedTarget::Pids(pids)
        }
    }

    fn signal_target(target: &VerifiedTarget, signal: libc::c_int) {
        match target {
            VerifiedTarget::Gone => {}
            VerifiedTarget::Group(pgid) => {
                if let Ok(pgid) = libc::pid_t::try_from(*pgid) {
                    if pgid > 1 {
                        unsafe {
                            let _ = libc::kill(-pgid, signal);
                        }
                    }
                }
            }
            VerifiedTarget::Pids(pids) => {
                for pid in pids {
                    if let Ok(pid) = libc::pid_t::try_from(*pid) {
                        if pid > 1 {
                            unsafe {
                                let _ = libc::kill(pid, signal);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Terminate all kernel-verified processes belonging to a dead host's child group
    /// (`SIGTERM` -> wait -> `SIGKILL` -> wait) and confirm they have exited.
    pub(super) fn terminate_verified_group(
        host_pid: u32,
        child_pid: u32,
        child_pgid: u32,
        child_start: ProcessStartId,
        session_ref: Option<&str>,
        require_strong_orphan_proof: bool,
        term_grace: Duration,
        kill_wait: Duration,
    ) -> Result<(), String> {
        let initial = resolve_verified_targets(
            host_pid,
            child_pid,
            child_pgid,
            child_start,
            session_ref,
            require_strong_orphan_proof,
        );
        if initial == VerifiedTarget::Gone {
            return Ok(());
        }
        signal_target(&initial, libc::SIGTERM);

        let term_deadline = Instant::now() + term_grace;
        while Instant::now() < term_deadline {
            std::thread::sleep(POLL_STEP);
            let current = resolve_verified_targets(
                host_pid,
                child_pid,
                child_pgid,
                child_start,
                session_ref,
                require_strong_orphan_proof,
            );
            if current == VerifiedTarget::Gone {
                return Ok(());
            }
        }

        // Re-verify before escalating to SIGKILL so a recycled PID can never be killed.
        let survivors = resolve_verified_targets(
            host_pid,
            child_pid,
            child_pgid,
            child_start,
            session_ref,
            require_strong_orphan_proof,
        );
        if survivors == VerifiedTarget::Gone {
            return Ok(());
        }
        signal_target(&survivors, libc::SIGKILL);

        let kill_deadline = Instant::now() + kill_wait;
        while Instant::now() < kill_deadline {
            std::thread::sleep(POLL_STEP);
            let current = resolve_verified_targets(
                host_pid,
                child_pid,
                child_pgid,
                child_start,
                session_ref,
                require_strong_orphan_proof,
            );
            if current == VerifiedTarget::Gone {
                return Ok(());
            }
        }

        let remaining = resolve_verified_targets(
            host_pid,
            child_pid,
            child_pgid,
            child_start,
            session_ref,
            require_strong_orphan_proof,
        );
        if remaining == VerifiedTarget::Gone {
            Ok(())
        } else {
            Err(format!(
                "Dead Native host {host_pid}'s agent child group {child_pgid} did not exit after SIGKILL."
            ))
        }
    }

    pub(super) fn ensure_dead_host_child_stopped(
        paths: &GxserverPaths,
        project_id: &str,
        session_id: &str,
    ) -> Result<(), String> {
        let path = record_path(paths, project_id, session_id);
        let Some(record) = read_record(&path) else {
            return Ok(());
        };
        // Never touch the child if the recorded host is still alive.
        if let Some(host_info) = proc_info(record.host_pid) {
            if !host_info.zombie && host_info.start == record.host_start {
                return Ok(());
            }
        }
        terminate_verified_group(
            record.host_pid,
            record.child_pid,
            record.child_pgid,
            record.child_start,
            record.session_ref.as_deref(),
            true,
            SELF_HEAL_SIGTERM_GRACE,
            SELF_HEAL_SIGKILL_WAIT,
        )?;
        remove_record_if_matches(&path, record.host_pid, record.child_pid);
        Ok(())
    }

    pub(super) fn process_start_id(pid: u32) -> Option<ProcessStartId> {
        proc_info(pid).map(|info| info.start)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn proc_info(pid: u32) -> Option<LiveProcInfo> {
        const MACOS_SZOMB: u32 = 5;
        let pid_i32 = i32::try_from(pid).ok().filter(|p| *p > 0)?;
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(
                pid_i32,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast(),
                size,
            )
        };
        if read != size {
            return None;
        }
        Some(LiveProcInfo {
            ppid: info.pbi_ppid,
            pgid: info.pbi_pgid,
            uid: info.pbi_uid,
            start: (info.pbi_start_tvsec, info.pbi_start_tvusec),
            zombie: info.pbi_status == MACOS_SZOMB,
        })
    }

    #[cfg(target_os = "macos")]
    fn list_all_pids() -> Vec<u32> {
        let mut pids = vec![0 as libc::pid_t; 4096];
        loop {
            let size = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
            let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
            if count <= 0 {
                return Vec::new();
            }
            if count as usize >= pids.len() && pids.len() < 1 << 20 {
                pids.resize(pids.len() * 4, 0);
                continue;
            }
            pids.truncate(count as usize);
            return pids
                .into_iter()
                .filter_map(|p| u32::try_from(p).ok().filter(|p| *p > 0))
                .collect();
        }
    }

    #[cfg(target_os = "macos")]
    fn read_process_env_var(pid: u32, name: &str) -> Option<String> {
        crate::zmx::process_table_macos::process_environment_value(i64::from(pid), name)
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn proc_info(pid: u32) -> Option<LiveProcInfo> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = stat.get(stat.rfind(')')? + 1..)?;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // After ")": state(0) ppid(1) pgrp(2) session(3) ... starttime(19)
        let state = fields.first()?.chars().next()?;
        let ppid = fields.get(1)?.parse::<u32>().ok()?;
        let pgid = fields.get(2)?.parse::<u32>().ok()?;
        let start = fields.get(19)?.parse::<u64>().ok()?;
        use std::os::unix::fs::MetadataExt as _;
        let uid = fs::metadata(format!("/proc/{pid}")).ok()?.uid();
        Some(LiveProcInfo {
            ppid,
            pgid,
            uid,
            start,
            zombie: matches!(state, 'Z' | 'X' | 'x'),
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn list_all_pids() -> Vec<u32> {
        let Ok(entries) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter(|pid| *pid > 0)
            .collect()
    }

    #[cfg(not(target_os = "macos"))]
    fn read_process_env_var(pid: u32, name: &str) -> Option<String> {
        let bytes = fs::read(format!("/proc/{pid}/environ")).ok()?;
        let prefix = format!("{name}=");
        for entry in bytes.split(|b| *b == 0) {
            if let Ok(text) = std::str::from_utf8(entry) {
                if let Some(value) = text.strip_prefix(&prefix) {
                    return Some(value.to_string());
                }
            }
        }
        None
    }
}

#[cfg(target_os = "macos")]
mod macos_watcher {
    use super::unix_impl::{proc_info, process_start_id, terminate_verified_group, ProcessStartId};
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::Shutdown;
    use std::os::fd::{AsRawFd as _, RawFd};
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const WATCHER_SIGTERM_GRACE: Duration = Duration::from_millis(1500);
    const WATCHER_SIGKILL_WAIT: Duration = Duration::from_millis(1500);
    const DAEMON_IDLE_EXIT_SECS: libc::time_t = 5;
    const DAEMON_CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
    const DAEMON_FLAP_FALLBACK_WINDOW: Duration = Duration::from_secs(2);

    static DAEMON_SPAWN_LOCK: Mutex<()> = Mutex::new(());

    #[derive(Clone, Debug, Serialize, Deserialize)]
    struct WatchRegistration {
        host_pid: u32,
        host_start: ProcessStartId,
        child_pid: u32,
        child_start: ProcessStartId,
        session_ref: Option<String>,
    }

    enum WatchBacking {
        Shared(UnixStream),
        Standalone(Child),
    }

    impl WatchBacking {
        fn disarm(self) {
            match self {
                Self::Shared(mut stream) => {
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
                    let _ = stream.write_all(b"disarm\n");
                    let _ = stream.flush();
                    let _ = stream.shutdown(Shutdown::Both);
                }
                Self::Standalone(mut child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }

    struct WatcherHandleState {
        disarmed: AtomicBool,
        backing: Mutex<Option<WatchBacking>>,
    }

    /// Client handle held by `ChildLifetime` on macOS. Uses the shared per-profile
    /// `acp-child-watch --daemon` when available and falls back to a standalone per-child
    /// `acp-child-watch` process if registration fails or the shared daemon disconnects
    /// unexpectedly. Normal teardown disarms cleanly; hard crashes (`SIGKILL` / abort) leave
    /// the watch armed so `kqueue` terminates the verified child process group on host exit.
    pub(super) struct WatcherHandle {
        state: Arc<WatcherHandleState>,
    }

    impl WatcherHandle {
        fn disarm_inner(&self) {
            let backing = {
                let mut guard = self.state.backing.lock().unwrap_or_else(|p| p.into_inner());
                self.state.disarmed.store(true, Ordering::Release);
                guard.take()
            };
            if let Some(backing) = backing {
                backing.disarm();
            }
        }

        pub(super) fn disarm(self) {
            self.disarm_inner();
        }
    }

    impl Drop for WatcherHandle {
        fn drop(&mut self) {
            self.disarm_inner();
        }
    }

    fn daemon_paths() -> (PathBuf, PathBuf, PathBuf) {
        let paths = crate::paths::get_gxserver_paths(None);
        (
            paths.runtime_dir.join("acp-cw.sock"),
            paths.runtime_dir.join("acp-cw.lock"),
            paths.runtime_dir.join("acp-cw-start.lock"),
        )
    }

    fn try_register_stream(socket_path: &Path, reg: &WatchRegistration) -> Option<UnixStream> {
        let mut stream = UnixStream::connect(socket_path).ok()?;
        let timeout = Some(Duration::from_millis(500));
        stream.set_read_timeout(timeout).ok()?;
        stream.set_write_timeout(timeout).ok()?;
        let mut line = serde_json::to_string(reg).ok()?;
        line.push('\n');
        stream.write_all(line.as_bytes()).ok()?;
        stream.flush().ok()?;
        let mut ack = String::new();
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        reader.read_line(&mut ack).ok()?;
        if ack.trim() != "ok" {
            return None;
        }
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(None);
        Some(stream)
    }

    fn acquire_startup_lock(lock_path: &Path, deadline: Instant) -> Option<fs::File> {
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(lock_path)
            .ok()?;
        loop {
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Some(file);
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn is_lock_held(lock_path: &Path) -> bool {
        let Ok(file) = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(lock_path)
        else {
            return false;
        };
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        rc != 0
    }

    fn spawn_daemon(socket_path: &Path, lock_path: &Path) -> Option<Child> {
        let exe = std::env::current_exe().ok()?;
        let mut cmd = Command::new(exe);
        // `ghostex` is a symlink to `gxserver` in installed builds, and `main.rs::invoked_as_cli`
        // dispatches on argv[0]'s basename (`ghostex`). Setting `arg0("ghostex")` guarantees the
        // watcher enters the CLI subcommand even when `current_exe()` resolved the symlink.
        cmd.arg0("ghostex")
            .arg("acp-child-watch")
            .arg("--daemon")
            .arg("--socket")
            .arg(socket_path)
            .arg("--lock")
            .arg(lock_path)
            .env_remove(super::super::channel::ACP_CHANNEL_SECRET_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        cmd.spawn().ok()
    }

    fn spawn_standalone(
        host_pid: u32,
        child_pid: u32,
        child_start: ProcessStartId,
        session_ref: Option<&str>,
    ) -> Option<Child> {
        let exe = std::env::current_exe().ok()?;
        let mut cmd = Command::new(exe);
        cmd.arg0("ghostex")
            .arg("acp-child-watch")
            .arg("--host-pid")
            .arg(host_pid.to_string())
            .arg("--child-pid")
            .arg(child_pid.to_string())
            .arg("--child-start")
            .arg(format!("{}.{}", child_start.0, child_start.1))
            .env_remove(super::super::channel::ACP_CHANNEL_SECRET_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        if let Some(session_ref) = session_ref.filter(|s| !s.is_empty()) {
            cmd.arg("--session-ref").arg(session_ref);
        }
        cmd.spawn().ok()
    }

    fn attach_shared_stream(reg: &WatchRegistration) -> Option<UnixStream> {
        if !child_is_alive(reg.child_pid, reg.child_start) {
            return None;
        }
        let (socket_path, lock_path, startup_lock_path) = daemon_paths();
        if let Some(parent) = socket_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Some(stream) = try_register_stream(&socket_path, reg) {
            return Some(stream);
        }

        // Single-flight daemon startup across threads in this process and across concurrent
        // `acp-host` processes sharing the same runtime directory.
        let _in_proc_guard = DAEMON_SPAWN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let deadline = Instant::now() + DAEMON_CONNECT_TIMEOUT;
        let _startup_lock = acquire_startup_lock(&startup_lock_path, deadline);

        if let Some(stream) = try_register_stream(&socket_path, reg) {
            return Some(stream);
        }
        if !child_is_alive(reg.child_pid, reg.child_start) {
            return None;
        }

        let mut spawned_child = if is_lock_held(&lock_path) {
            None
        } else {
            spawn_daemon(&socket_path, &lock_path)
        };

        let mut connected: Option<UnixStream> = None;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(15));
            if !child_is_alive(reg.child_pid, reg.child_start) {
                break;
            }
            if let Some(stream) = try_register_stream(&socket_path, reg) {
                connected = Some(stream);
                break;
            }
            if let Some(child) = spawned_child.as_mut() {
                match child.try_wait() {
                    Ok(Some(_)) => {
                        // Spawned daemon exited early and has now been reaped.
                        spawned_child = None;
                        if let Some(stream) = try_register_stream(&socket_path, reg) {
                            connected = Some(stream);
                        }
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        spawned_child = None;
                        break;
                    }
                }
            }
        }
        if connected.is_none() && child_is_alive(reg.child_pid, reg.child_start) {
            connected = try_register_stream(&socket_path, reg);
        }

        match (connected, spawned_child) {
            (Some(stream), Some(mut child)) => {
                if child.try_wait().ok().flatten().is_some() {
                    return Some(stream);
                }
                let child_slot = Arc::new(Mutex::new(Some(child)));
                let reaper_slot = Arc::clone(&child_slot);
                if std::thread::Builder::new()
                    .name("acp-cw-reap".to_string())
                    .stack_size(128 * 1024)
                    .spawn(move || {
                        let maybe_child =
                            reaper_slot.lock().unwrap_or_else(|p| p.into_inner()).take();
                        if let Some(mut child) = maybe_child {
                            let _ = child.wait();
                        }
                    })
                    .is_ok()
                {
                    return Some(stream);
                }
                // Thread spawn failed under severe resource pressure: disarm, reap our child, and
                // let the caller fall back.
                WatchBacking::Shared(stream).disarm();
                let maybe_child = child_slot.lock().unwrap_or_else(|p| p.into_inner()).take();
                if let Some(mut child) = maybe_child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                None
            }
            (Some(stream), None) => Some(stream),
            (None, Some(mut child)) => {
                // We could not register with the daemon we spawned within the startup deadline;
                // terminate and reap it so it never lingers as an orphan or zombie.
                if child.try_wait().ok().flatten().is_none() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                None
            }
            (None, None) => None,
        }
    }

    /// Monitor a shared daemon connection with zero idle CPU/wakeups (`read` blocks in kernel).
    /// If the daemon crashes or disconnects unexpectedly while the host and child are still alive,
    /// immediately re-register with a fresh shared daemon (or fall back to a standalone
    /// `acp-child-watch` process if the shared daemon fails or flaps) so crash-kill coverage is
    /// never silently lost.
    fn spawn_shared_monitor(
        state: Arc<WatcherHandleState>,
        mut monitor_stream: UnixStream,
        reg: WatchRegistration,
    ) {
        let _ = std::thread::Builder::new()
            .name("acp-cw-monitor".to_string())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut attached_at = Instant::now();
                let mut buf = [0_u8; 16];
                loop {
                    match monitor_stream.read(&mut buf) {
                        Ok(n) if n > 0 => continue,
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Ok(_) | Err(_) => {}
                    }
                    if state.disarmed.load(Ordering::Acquire) {
                        break;
                    }
                    if !child_is_alive(reg.child_pid, reg.child_start) {
                        break;
                    }

                    // If the shared daemon flapped rapidly, skip straight to a standalone watcher
                    // so we never spin restarting a failing daemon.
                    let flapping = attached_at.elapsed() < DAEMON_FLAP_FALLBACK_WINDOW;
                    let replacement = if !flapping {
                        if let Some(stream) = attach_shared_stream(&reg) {
                            match stream.try_clone() {
                                Ok(cloned) => Some((WatchBacking::Shared(stream), Some(cloned))),
                                Err(_) => {
                                    WatchBacking::Shared(stream).disarm();
                                    spawn_standalone(
                                        reg.host_pid,
                                        reg.child_pid,
                                        reg.child_start,
                                        reg.session_ref.as_deref(),
                                    )
                                    .map(|child| (WatchBacking::Standalone(child), None))
                                }
                            }
                        } else {
                            spawn_standalone(
                                reg.host_pid,
                                reg.child_pid,
                                reg.child_start,
                                reg.session_ref.as_deref(),
                            )
                            .map(|child| (WatchBacking::Standalone(child), None))
                        }
                    } else {
                        spawn_standalone(
                            reg.host_pid,
                            reg.child_pid,
                            reg.child_start,
                            reg.session_ref.as_deref(),
                        )
                        .map(|child| (WatchBacking::Standalone(child), None))
                    };

                    let Some((new_backing, next_monitor)) = replacement else {
                        break;
                    };

                    let old_backing = {
                        let mut guard = state.backing.lock().unwrap_or_else(|p| p.into_inner());
                        if state.disarmed.load(Ordering::Acquire) {
                            drop(guard);
                            new_backing.disarm();
                            break;
                        }
                        guard.replace(new_backing)
                    };
                    drop(old_backing);

                    match next_monitor {
                        Some(next_stream) => {
                            monitor_stream = next_stream;
                            attached_at = Instant::now();
                        }
                        None => break,
                    }
                }
            });
    }

    /// Registers `(host_pid, child_pid)` with the shared per-profile `acp-child-watch --daemon`,
    /// starting the daemon on demand if it is not yet running. Consolidates N per-session watcher
    /// processes (~1.8 MB each) into one kernel-idle `kqueue` process per profile, with automatic
    /// fallback to a standalone per-child `acp-child-watch` process if shared registration fails
    /// or the daemon exits unexpectedly.
    pub(super) fn attach(
        host_pid: u32,
        host_start: Option<ProcessStartId>,
        child_pid: u32,
        child_start: ProcessStartId,
        session_ref: Option<&str>,
    ) -> Option<WatcherHandle> {
        let session_ref_owned = session_ref.filter(|s| !s.is_empty()).map(str::to_string);
        if let Some(host_start) = host_start {
            let reg = WatchRegistration {
                host_pid,
                host_start,
                child_pid,
                child_start,
                session_ref: session_ref_owned.clone(),
            };
            if let Some(stream) = attach_shared_stream(&reg) {
                let monitor_stream = stream.try_clone().ok();
                let state = Arc::new(WatcherHandleState {
                    disarmed: AtomicBool::new(false),
                    backing: Mutex::new(Some(WatchBacking::Shared(stream))),
                });
                if let Some(monitor_stream) = monitor_stream {
                    spawn_shared_monitor(Arc::clone(&state), monitor_stream, reg);
                }
                return Some(WatcherHandle { state });
            }
        }

        let standalone = spawn_standalone(
            host_pid,
            child_pid,
            child_start,
            session_ref_owned.as_deref(),
        )?;
        Some(WatcherHandle {
            state: Arc::new(WatcherHandleState {
                disarmed: AtomicBool::new(false),
                backing: Mutex::new(Some(WatchBacking::Standalone(standalone))),
            }),
        })
    }

    fn parse_start(raw: &str) -> Option<ProcessStartId> {
        let (sec, usec) = raw.split_once('.')?;
        Some((sec.parse().ok()?, usec.parse().ok()?))
    }

    fn register_exit_event(kq: libc::c_int, pid: u32) -> Result<(), Option<i32>> {
        let change = libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let rc = unsafe { libc::kevent(kq, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().raw_os_error())
        }
    }

    fn unregister_exit_event(kq: libc::c_int, pid: u32) {
        let change = libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_DELETE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let _ = unsafe { libc::kevent(kq, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
    }

    fn register_read_event(kq: libc::c_int, fd: RawFd) -> bool {
        let change = libc::kevent {
            ident: fd as libc::uintptr_t,
            filter: libc::EVFILT_READ,
            flags: libc::EV_ADD,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        unsafe { libc::kevent(kq, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) == 0 }
    }

    fn spawn_termination(reg: WatchRegistration) {
        let _ = std::thread::Builder::new()
            .name("acp-cw-terminate".to_string())
            .spawn(move || {
                let _ = terminate_verified_group(
                    reg.host_pid,
                    reg.child_pid,
                    reg.child_pid,
                    reg.child_start,
                    reg.session_ref.as_deref(),
                    false,
                    WATCHER_SIGTERM_GRACE,
                    WATCHER_SIGKILL_WAIT,
                );
            });
    }

    fn host_is_alive(host_pid: u32, host_start: ProcessStartId) -> bool {
        proc_info(host_pid).is_some_and(|info| !info.zombie && info.start == host_start)
    }

    fn child_is_alive(child_pid: u32, child_start: ProcessStartId) -> bool {
        proc_info(child_pid).is_some_and(|info| !info.zombie && info.start == child_start)
    }

    struct ClientState {
        stream: UnixStream,
        buf: Vec<u8>,
        watch_id: Option<u64>,
    }

    struct ActiveWatch {
        reg: WatchRegistration,
        client_fd: Option<RawFd>,
    }

    fn remove_watch(
        kq: libc::c_int,
        watch_id: u64,
        active: &mut HashMap<u64, ActiveWatch>,
        by_host: &mut HashMap<u32, Vec<u64>>,
        by_child: &mut HashMap<u32, u64>,
        clients: &mut HashMap<RawFd, ClientState>,
    ) -> Option<ActiveWatch> {
        let watch = active.remove(&watch_id)?;
        if let Some(fd) = watch.client_fd {
            clients.remove(&fd);
        }
        if by_child.get(&watch.reg.child_pid) == Some(&watch_id) {
            by_child.remove(&watch.reg.child_pid);
            unregister_exit_event(kq, watch.reg.child_pid);
        }
        if let Some(ids) = by_host.get_mut(&watch.reg.host_pid) {
            ids.retain(|id| *id != watch_id);
            if ids.is_empty() {
                by_host.remove(&watch.reg.host_pid);
                unregister_exit_event(kq, watch.reg.host_pid);
            }
        }
        Some(watch)
    }

    fn run_daemon(socket_path: &Path, lock_path: &Path) -> i32 {
        if let Some(parent) = lock_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(lock_file) = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(lock_path)
        else {
            return 1;
        };
        if unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            // Another daemon already owns this profile's watcher socket.
            return 0;
        }
        let _ = fs::remove_file(socket_path);
        let Ok(listener) = UnixListener::bind(socket_path) else {
            return 1;
        };
        let _ = fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600));
        if listener.set_nonblocking(true).is_err() {
            let _ = fs::remove_file(socket_path);
            return 1;
        }

        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            let _ = fs::remove_file(socket_path);
            return 1;
        }
        let listener_fd = listener.as_raw_fd();
        if !register_read_event(kq, listener_fd) {
            unsafe { libc::close(kq) };
            let _ = fs::remove_file(socket_path);
            return 1;
        }

        let self_pid = std::process::id();
        let mut next_watch_id: u64 = 1;
        let mut clients: HashMap<RawFd, ClientState> = HashMap::new();
        let mut active: HashMap<u64, ActiveWatch> = HashMap::new();
        let mut by_host: HashMap<u32, Vec<u64>> = HashMap::new();
        let mut by_child: HashMap<u32, u64> = HashMap::new();
        let mut events: [libc::kevent; 32] = unsafe { std::mem::zeroed() };
        let idle_timeout = libc::timespec {
            tv_sec: DAEMON_IDLE_EXIT_SECS,
            tv_nsec: 0,
        };

        loop {
            let timeout_ptr = if active.is_empty() && clients.is_empty() {
                &idle_timeout as *const libc::timespec
            } else {
                std::ptr::null()
            };
            let n = unsafe {
                libc::kevent(
                    kq,
                    std::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    events.len() as libc::c_int,
                    timeout_ptr,
                )
            };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if n == 0 {
                if active.is_empty() && clients.is_empty() {
                    // Drain any racing connection before exiting cleanly.
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stream.set_nonblocking(true).is_ok() {
                                let fd = stream.as_raw_fd();
                                if register_read_event(kq, fd) {
                                    clients.insert(
                                        fd,
                                        ClientState {
                                            stream,
                                            buf: Vec::new(),
                                            watch_id: None,
                                        },
                                    );
                                    continue;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                continue;
            }

            for event in &events[..(n as usize)] {
                if event.filter == libc::EVFILT_READ && event.ident == listener_fd as usize {
                    loop {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                if stream.set_nonblocking(true).is_ok() {
                                    let fd = stream.as_raw_fd();
                                    if register_read_event(kq, fd) {
                                        clients.insert(
                                            fd,
                                            ClientState {
                                                stream,
                                                buf: Vec::new(),
                                                watch_id: None,
                                            },
                                        );
                                    }
                                }
                            }
                            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(_) => break,
                        }
                    }
                    continue;
                }

                if event.filter == libc::EVFILT_READ {
                    let fd = event.ident as RawFd;
                    let mut eof = false;
                    let mut lines = Vec::new();
                    if let Some(client) = clients.get_mut(&fd) {
                        let mut tmp = [0_u8; 512];
                        loop {
                            match client.stream.read(&mut tmp) {
                                Ok(0) => {
                                    eof = true;
                                    break;
                                }
                                Ok(read_len) => {
                                    client.buf.extend_from_slice(&tmp[..read_len]);
                                    if client.buf.len() > 8192 {
                                        eof = true;
                                        break;
                                    }
                                }
                                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                                Err(_) => {
                                    eof = true;
                                    break;
                                }
                            }
                        }
                        while let Some(pos) = client.buf.iter().position(|b| *b == b'\n') {
                            let raw = client.buf.drain(..=pos).collect::<Vec<u8>>();
                            if let Ok(text) = String::from_utf8(raw) {
                                lines.push(text.trim().to_string());
                            }
                        }
                    }

                    let mut close_client = eof;
                    for line in lines {
                        if line.is_empty() {
                            continue;
                        }
                        let existing_watch = clients.get(&fd).and_then(|c| c.watch_id);
                        if let Some(watch_id) = existing_watch {
                            if line == "disarm" {
                                remove_watch(
                                    kq,
                                    watch_id,
                                    &mut active,
                                    &mut by_host,
                                    &mut by_child,
                                    &mut clients,
                                );
                                close_client = false;
                                break;
                            }
                            continue;
                        }
                        let Ok(reg) = serde_json::from_str::<WatchRegistration>(&line) else {
                            close_client = true;
                            break;
                        };
                        if reg.host_pid <= 1
                            || reg.child_pid <= 1
                            || reg.host_pid == reg.child_pid
                            || reg.child_pid == self_pid
                        {
                            close_client = true;
                            break;
                        }
                        if let Some(existing_id) = by_child.get(&reg.child_pid).copied() {
                            remove_watch(
                                kq,
                                existing_id,
                                &mut active,
                                &mut by_host,
                                &mut by_child,
                                &mut clients,
                            );
                        }
                        if !by_host.contains_key(&reg.host_pid) {
                            if let Err(err) = register_exit_event(kq, reg.host_pid) {
                                if err == Some(libc::ESRCH)
                                    || !host_is_alive(reg.host_pid, reg.host_start)
                                {
                                    spawn_termination(reg);
                                }
                                close_client = true;
                                break;
                            }
                        }
                        if !host_is_alive(reg.host_pid, reg.host_start) {
                            if !by_host.contains_key(&reg.host_pid) {
                                unregister_exit_event(kq, reg.host_pid);
                            }
                            spawn_termination(reg);
                            close_client = true;
                            break;
                        }
                        if let Err(err) = register_exit_event(kq, reg.child_pid) {
                            if !by_host.contains_key(&reg.host_pid) {
                                unregister_exit_event(kq, reg.host_pid);
                            }
                            if !host_is_alive(reg.host_pid, reg.host_start) {
                                spawn_termination(reg);
                            } else if err != Some(libc::ESRCH) {
                                close_client = true;
                                break;
                            }
                            close_client = true;
                            break;
                        }
                        if !child_is_alive(reg.child_pid, reg.child_start) {
                            unregister_exit_event(kq, reg.child_pid);
                            if !by_host.contains_key(&reg.host_pid) {
                                unregister_exit_event(kq, reg.host_pid);
                            }
                            if !host_is_alive(reg.host_pid, reg.host_start) {
                                spawn_termination(reg);
                            }
                            close_client = true;
                            break;
                        }

                        let watch_id = next_watch_id;
                        next_watch_id += 1;
                        by_host.entry(reg.host_pid).or_default().push(watch_id);
                        by_child.insert(reg.child_pid, watch_id);
                        active.insert(
                            watch_id,
                            ActiveWatch {
                                reg,
                                client_fd: Some(fd),
                            },
                        );
                        if let Some(client) = clients.get_mut(&fd) {
                            client.watch_id = Some(watch_id);
                            let _ = client.stream.write_all(b"ok\n");
                        }
                    }

                    if close_client {
                        if let Some(client) = clients.remove(&fd) {
                            if let Some(watch_id) = client.watch_id {
                                if let Some(watch) = active.get_mut(&watch_id) {
                                    watch.client_fd = None;
                                    // If the host closed without disarming and is already gone,
                                    // trigger termination immediately; otherwise keep the
                                    // `EVFILT_PROC` watch armed until host/child exits.
                                    if !host_is_alive(watch.reg.host_pid, watch.reg.host_start) {
                                        if let Some(removed) = remove_watch(
                                            kq,
                                            watch_id,
                                            &mut active,
                                            &mut by_host,
                                            &mut by_child,
                                            &mut clients,
                                        ) {
                                            spawn_termination(removed.reg);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    continue;
                }

                if event.filter == libc::EVFILT_PROC {
                    let exited_pid = event.ident as u32;
                    if let Some(watch_ids) = by_host.remove(&exited_pid) {
                        for watch_id in watch_ids {
                            if let Some(watch) = remove_watch(
                                kq,
                                watch_id,
                                &mut active,
                                &mut by_host,
                                &mut by_child,
                                &mut clients,
                            ) {
                                spawn_termination(watch.reg);
                            }
                        }
                    }
                    if let Some(watch_id) = by_child.remove(&exited_pid) {
                        if let Some(watch) = remove_watch(
                            kq,
                            watch_id,
                            &mut active,
                            &mut by_host,
                            &mut by_child,
                            &mut clients,
                        ) {
                            if !host_is_alive(watch.reg.host_pid, watch.reg.host_start) {
                                spawn_termination(watch.reg);
                            }
                        }
                    }
                }
            }
        }

        unsafe { libc::close(kq) };
        let _ = fs::remove_file(socket_path);
        drop(listener);
        drop(lock_file);
        0
    }

    pub(super) fn run(args: &[String]) -> i32 {
        if args.iter().any(|arg| arg == "--daemon") {
            let mut socket_path: Option<PathBuf> = None;
            let mut lock_path: Option<PathBuf> = None;
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "--socket" => {
                        i += 1;
                        socket_path = args.get(i).map(PathBuf::from);
                    }
                    "--lock" => {
                        i += 1;
                        lock_path = args.get(i).map(PathBuf::from);
                    }
                    _ => {}
                }
                i += 1;
            }
            let (default_socket, default_lock, _) = daemon_paths();
            return run_daemon(
                socket_path.as_deref().unwrap_or(&default_socket),
                lock_path.as_deref().unwrap_or(&default_lock),
            );
        }

        let mut host_pid: Option<u32> = None;
        let mut child_pid: Option<u32> = None;
        let mut child_start: Option<ProcessStartId> = None;
        let mut session_ref: Option<String> = None;

        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--host-pid" => {
                    i += 1;
                    host_pid = args.get(i).and_then(|v| v.parse().ok());
                }
                "--child-pid" => {
                    i += 1;
                    child_pid = args.get(i).and_then(|v| v.parse().ok());
                }
                "--child-start" => {
                    i += 1;
                    child_start = args.get(i).and_then(|v| parse_start(v));
                }
                "--session-ref" => {
                    i += 1;
                    session_ref = args.get(i).cloned();
                }
                _ => {}
            }
            i += 1;
        }

        let (Some(host_pid), Some(child_pid), Some(child_start)) =
            (host_pid, child_pid, child_start)
        else {
            return 2;
        };
        let self_pid = std::process::id();
        if host_pid <= 1 || child_pid <= 1 || host_pid == child_pid || child_pid == self_pid {
            return 2;
        }

        let terminate_now = || {
            let _ = terminate_verified_group(
                host_pid,
                child_pid,
                child_pid,
                child_start,
                session_ref.as_deref(),
                false,
                WATCHER_SIGTERM_GRACE,
                WATCHER_SIGKILL_WAIT,
            );
        };

        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            return 1;
        }

        // Register host exit first, then verify `getppid() == host_pid`. Because this watcher is
        // spawned directly by `host_pid`, checking `getppid()` after registration is race-free
        // and immune to PID recycling of `host_pid`.
        if let Err(err) = register_exit_event(kq, host_pid) {
            unsafe {
                libc::close(kq);
            }
            if err == Some(libc::ESRCH) || unsafe { libc::getppid() } != host_pid as libc::pid_t {
                terminate_now();
            }
            return 0;
        }
        if unsafe { libc::getppid() } != host_pid as libc::pid_t {
            unsafe {
                libc::close(kq);
            }
            terminate_now();
            return 0;
        }

        // Register child exit so the watcher terminates promptly if the child exits while the host
        // is still alive (e.g. normal shutdown or child restart).
        if let Err(err) = register_exit_event(kq, child_pid) {
            unsafe {
                libc::close(kq);
            }
            if unsafe { libc::getppid() } != host_pid as libc::pid_t {
                terminate_now();
            } else if err != Some(libc::ESRCH) {
                return 1;
            }
            return 0;
        }
        // If `child_pid` already exited (or was recycled) before registration, exit unless host
        // also died.
        let child_matches =
            proc_info(child_pid).is_some_and(|info| !info.zombie && info.start == child_start);
        if !child_matches {
            unsafe {
                libc::close(kq);
            }
            if unsafe { libc::getppid() } != host_pid as libc::pid_t {
                terminate_now();
            }
            return 0;
        }

        // Block in kernel with 0% CPU until either `host_pid` or `child_pid` exits.
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        loop {
            let n =
                unsafe { libc::kevent(kq, std::ptr::null(), 0, &mut event, 1, std::ptr::null()) };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if n == 0 {
                continue;
            }
            let exited_pid = event.ident as u32;
            if exited_pid == host_pid {
                unsafe {
                    libc::close(kq);
                }
                terminate_now();
                return 0;
            }
            if exited_pid == child_pid {
                unsafe {
                    libc::close(kq);
                }
                // If the host died concurrently, still ensure no descendants survive in the group.
                if unsafe { libc::getppid() } != host_pid as libc::pid_t
                    || process_start_id(host_pid).is_none()
                {
                    terminate_now();
                }
                return 0;
            }
        }

        unsafe {
            libc::close(kq);
        }
        if unsafe { libc::getppid() } != host_pid as libc::pid_t {
            terminate_now();
        }
        0
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::Child;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// Put `child` into a per-child Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    /// When `acp-host` exits, crashes, or is terminated (or drops `ChildLifetime`), Windows closes
    /// the uninherited handle and immediately terminates the agent child and all its descendants.
    pub(super) fn attach_kill_on_close_job(child: &Child) -> Option<OwnedHandle> {
        let raw_job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw_job.is_null() {
            return None;
        }
        // SAFETY: `raw_job` is a newly created kernel handle owned exclusively by this process.
        let job = unsafe { OwnedHandle::from_raw_handle(raw_job as _) };
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let limited = unsafe {
            SetInformationJobObject(
                job.as_raw_handle() as _,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if limited == 0 {
            return None;
        }
        let assigned = unsafe {
            AssignProcessToJobObject(job.as_raw_handle() as _, child.as_raw_handle() as _)
        };
        if assigned == 0 {
            return None;
        }
        Some(job)
    }
}
