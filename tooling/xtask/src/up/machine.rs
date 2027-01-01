//! What this computer has room for: memory, disk and other builds.

use std::path::Path;
use std::process::Command;

use super::store;
use crate::bail;
use crate::util::{root, Res};

const GB: u64 = 1_000_000_000;
/// The largest single compile (gxserver's own code) took 8.3 GB on 1 January 2027, with one job or many.
const LEAST_MEMORY: u64 = 10;
/// What stays free for the user's own programs.
const SPARE_MEMORY: u64 = 8;
/// Two builds run side by side (the app and its server), each with this many jobs of about 4 GB.
const MEMORY_PER_JOB: u64 = 8;
const MOST_JOBS: u64 = 8;
/// GB a first build writes, and a later one at most.
const FIRST_BUILD: u64 = 25;
const NEXT_BUILD: u64 = 8;
/// GB for the installed app, the version before it and the copies of the database.
const INSTALL: u64 = 4;

/// Refuses when the update would fill the disk or the memory; otherwise how many jobs may run at once.
pub fn check_room(built_before: bool) -> Res<u64> {
    let kept = store::make_folder()?;
    let build = if built_before {
        NEXT_BUILD
    } else {
        FIRST_BUILD
    };
    for (folder, needed) in [(root(), build + INSTALL), (kept.as_path(), INSTALL)] {
        if let Some(free) = free_disk(folder).map(|bytes| bytes / GB) {
            if free < needed {
                bail!(
                    "Only {free} GB is free on the disk of {}, and this needs {needed} GB. Make room, then run cargo up again.",
                    folder.display()
                );
            }
        }
    }
    if let Some(set) = std::env::var("CARGO_BUILD_JOBS")
        .ok()
        .and_then(|jobs| jobs.trim().parse::<u64>().ok())
        .filter(|jobs| *jobs > 0)
    {
        return Ok(set);
    }
    let Some(free) = free_memory().map(|bytes| bytes / GB) else {
        return Ok(1);
    };
    // A computer whose heavy work takes turns waits for room by itself (in_turn).
    if free < LEAST_MEMORY && !takes_turns() {
        bail!("Only {free} GB of memory is free, and the build needs {LEAST_MEMORY} GB. Close something large, then run cargo up again.");
    }
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get() as u64);
    Ok(jobs(free, cores))
}

fn jobs(free: u64, cores: u64) -> u64 {
    (free.saturating_sub(SPARE_MEMORY) / MEMORY_PER_JOB).clamp(1, MOST_JOBS.min((cores / 2).max(1)))
}

/// Whether this Linux computer lets heavy work take turns (tooling/test-slot).
fn takes_turns() -> bool {
    cfg!(target_os = "linux")
        && crate::rebuild::on_path("python3").is_some()
        && crate::util::stdout_if_ok(Command::new("systemctl").args([
            "--user",
            "show",
            "-P",
            "FragmentPath",
            "ghostex-agent-work.slice",
        ]))
        .is_some_and(|path| !path.trim().is_empty())
}

/// The build, at low priority, and as the next in line where heavy work takes turns: the user is waiting for this one.
pub fn in_turn(program: &Path, args: &[&str]) -> Command {
    if !cfg!(target_os = "linux") {
        let mut command = crate::util::command(program);
        command.args(args);
        return command;
    }
    let tooling = root().join("tooling");
    let mut command = crate::util::command("bash");
    // The wait can be long and memory shorter after it, so the number of jobs is looked at again; one the user set stays.
    let fewer = if std::env::var_os("CARGO_BUILD_JOBS").is_some() {
        String::new()
    } else {
        format!("now=$(awk '/^MemAvailable:/ {{ jobs = int(($2 * 1024 / {GB} - {SPARE_MEMORY}) / {MEMORY_PER_JOB}); print jobs < 1 ? 1 : jobs }}' /proc/meminfo) && [ \"$now\" -lt \"${{CARGO_BUILD_JOBS:-1}}\" ] && export CARGO_BUILD_JOBS=\"$now\"; ")
    };
    if takes_turns() {
        command
            .arg("-c")
            .arg(format!("limits=$(\"$0\" take build --pid $$ --first) || exit; {fewer}exec \"$1\" $limits \"${{@:2}}\""))
            .arg(tooling.join("test-slot"))
            .arg(tooling.join("agent-run.sh"));
    } else {
        command.arg(tooling.join("agent-run.sh"));
    }
    command.arg(program).args(args);
    command
}

#[cfg(unix)]
fn free_disk(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut about: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(path.as_ptr(), &mut about) } == 0)
        .then(|| about.f_bavail as u64 * about.f_frsize as u64)
}

#[cfg(target_os = "linux")]
fn free_memory() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kilobytes = text
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    Some(kilobytes.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
}

/// Free memory plus what macOS gives back at once: files it only remembers, which its speculative pages are among.
#[cfg(target_os = "macos")]
fn free_memory() -> Option<u64> {
    let text = crate::util::stdout_if_ok(&mut Command::new("/usr/bin/vm_stat"))?;
    let page: u64 = text
        .split_once("page size of ")?
        .1
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |name: &str| {
        text.lines().find_map(|line| {
            line.strip_prefix(name)?
                .trim()
                .trim_end_matches('.')
                .parse::<u64>()
                .ok()
        })
    };
    Some(
        page * (pages("Pages free:")?
            + pages("Pages purgeable:").unwrap_or(0)
            + pages("File-backed pages:").unwrap_or(0)),
    )
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(status: *mut [u64; 8]) -> i32;
    fn GetDiskFreeSpaceExW(
        folder: *const u16,
        free: *mut u64,
        total: *mut u64,
        all: *mut u64,
    ) -> i32;
}

/// MEMORYSTATUSEX: its own length and the load share the first eight bytes, then total and available physical memory.
#[cfg(windows)]
fn free_memory() -> Option<u64> {
    let mut status = [0u64; 8];
    status[0] = 64;
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then(|| status[2])
}

#[cfg(windows)]
fn free_disk(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    (unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0)
        .then_some(free)
}

#[cfg(test)]
mod tests {
    #[test]
    fn jobs_follow_the_free_memory() {
        assert_eq!(super::jobs(7, 32), 1);
        assert_eq!(super::jobs(9, 10), 1);
        assert_eq!(super::jobs(40, 32), 4);
        assert_eq!(super::jobs(200, 32), 8);
        assert_eq!(super::jobs(200, 4), 2);
    }
}
