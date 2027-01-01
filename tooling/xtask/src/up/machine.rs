//! What this computer has room for: memory, disk and other builds.

use std::path::Path;
use std::process::Command;

use super::store;
use crate::bail;
use crate::util::{root, Res};

const GB: u64 = 1_000_000_000;
/// A cold build of the app and its server side by side on 1 January 2027: 10 GB with 16 jobs for each, 14 GB for a moment when one of the two largest parts compiles, which it takes with few jobs too.
const LEAST_MEMORY: u64 = 10;
/// Jobs for each of the two builds: 3 for every 2 GB, as measured there.
const JOBS: u64 = 3;
const JOBS_MEMORY: u64 = 2;
/// One compile takes about 0.3 GB, so fewer than this save next to nothing and a whole build would crawl for one short moment of little memory.
const LEAST_JOBS: u64 = 4;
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
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get() as u64);
    let Some(free) = free_memory().map(|bytes| bytes / GB) else {
        return Ok(jobs(0, cores));
    };
    // A computer whose heavy work takes turns waits for room by itself (in_turn).
    if free < LEAST_MEMORY && !takes_turns() {
        bail!("Only {free} GB of memory is free, and the build needs {LEAST_MEMORY} GB. Close something large, then run cargo up again.");
    }
    Ok(jobs(free, cores))
}

/// CDXC:Build 2027-01-01 DECISION: the user wants a strong computer to use all its cores ("can we do more?", after 1 job on a Mac with 18 cores), so this is cargo's own default, and only memory that is really short lowers it.
fn jobs(free: u64, cores: u64) -> u64 {
    (free * JOBS / JOBS_MEMORY)
        .max(LEAST_JOBS)
        .min(cores.max(1))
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

/// Lowers CARGO_BUILD_JOBS when memory got short: on the computer, or inside the limit heavy work shares. Counted there like in tooling/test-slot: file caches are free, because Linux takes them back by itself.
fn fewer_jobs() -> String {
    format!(
        r#"group=/sys/fs/cgroup$(systemctl --user show -P ControlGroup ghostex-agent-work.slice); now=$(set --; for f in "$group"/memory.high "$group"/memory.swap.current "$group"/memory.stat; do [ -r "$f" ] && set -- "$@" "$f"; done; awk '
FILENAME ~ /memory.high$/ && $1 != "max" {{ limit = $1 }}
FILENAME ~ /swap.current$/ {{ used += $1 }}
$1 == "anon" || $1 == "shmem" {{ used += $2 }}
$1 == "MemAvailable:" {{ free = $2 * 1024 }}
END {{ if (limit && limit - used < free) free = limit - used; jobs = int(int(free / {GB}) * {JOBS} / {JOBS_MEMORY}); print jobs < {LEAST_JOBS} ? {LEAST_JOBS} : jobs }}
' "$@" /proc/meminfo) && [ "$now" -lt "${{CARGO_BUILD_JOBS:-1}}" ] && export CARGO_BUILD_JOBS="$now"; "#
    )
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
        fewer_jobs()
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

/// What macOS itself counts as available (`memory_pressure -Q`): it also compresses or writes out what other programs leave unused, so its free pages alone say far too little.
#[cfg(target_os = "macos")]
fn free_memory() -> Option<u64> {
    let numbers = crate::util::stdout_if_ok(Command::new("/usr/sbin/sysctl").args([
        "-n",
        "hw.memsize",
        "kern.memorystatus_level",
    ]))?;
    let mut numbers = numbers.split_whitespace().map(|n| n.parse::<u64>().ok());
    let (total, percent) = (numbers.next()??, numbers.next()??);
    Some(total / 100 * percent)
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
        assert_eq!(super::jobs(0, 32), 4);
        assert_eq!(super::jobs(0, 2), 2);
        assert_eq!(super::jobs(10, 10), 10);
        assert_eq!(super::jobs(10, 32), 15);
        assert_eq!(super::jobs(20, 18), 18);
        assert_eq!(super::jobs(200, 32), 32);
    }
}
