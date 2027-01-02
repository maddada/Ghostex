//! macOS system memory (`hw.memsize`, `vm.swapusage`, `host_statistics64`) and per-process
//! `phys_footprint` (`proc_pid_rusage`) + CPU% sampling.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use super::model::{CleanTmpResult, SampledProcess, SystemMemory, TmpfsInfo};

const SESSION_TAG: &str = "ZMX_SESSION";

struct CpuSample {
    ns: u64,
    at: Instant,
}

static PREV_CPU: LazyLock<Mutex<HashMap<(u32, u64), CpuSample>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn memory_metric_name() -> &'static str {
    "phys_footprint"
}

pub(crate) fn read_system_memory() -> SystemMemory {
    let total_bytes = sysctl_u64(c"hw.memsize").unwrap_or(0);
    let (swap_total_bytes, swap_used_bytes) = read_swap_usage().unwrap_or((0, 0));
    let available_bytes = read_available_bytes(total_bytes).unwrap_or(0);
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    SystemMemory {
        total_bytes,
        available_bytes,
        used_bytes,
        swap_total_bytes,
        swap_used_bytes,
        tmpfs_is_ram: false,
        tmpfs_used_bytes: 0,
        tmpfs_total_bytes: 0,
    }
}

fn sysctl_u64(name: &std::ffi::CStr) -> Option<u64> {
    let mut value: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&mut value as *mut u64).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0).then_some(value)
}

fn read_swap_usage() -> Option<(u64, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct XswUsage {
        xsu_total: u64,
        xsu_avail: u64,
        xsu_used: u64,
        xsu_pagesize: u32,
        xsu_encrypted: u8,
        _pad: [u8; 3],
    }
    let mut usage = XswUsage::default();
    let mut size = std::mem::size_of::<XswUsage>();
    let status = unsafe {
        libc::sysctlbyname(
            c"vm.swapusage".as_ptr(),
            (&mut usage as *mut XswUsage).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0).then_some((usage.xsu_total, usage.xsu_used))
}

fn read_available_bytes(total_bytes: u64) -> Option<u64> {
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page_size = u64::try_from(page_size).ok()?;
    let mut count = (std::mem::size_of::<libc::vm_statistics64>()
        / std::mem::size_of::<libc::integer_t>())
        as libc::mach_msg_type_number_t;
    let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    #[allow(deprecated)]
    let host = unsafe { libc::mach_host_self() };
    let status = unsafe {
        libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            (&mut stats as *mut libc::vm_statistics64).cast(),
            &mut count,
        )
    };
    if status != libc::KERN_SUCCESS {
        return None;
    }
    // Free + inactive + speculative + purgeable pages are readily available/reclaimable.
    let reclaimable_pages = u64::from(stats.free_count)
        .saturating_add(u64::from(stats.inactive_count))
        .saturating_add(u64::from(stats.speculative_count))
        .saturating_add(u64::from(stats.purgeable_count));
    Some(reclaimable_pages.saturating_mul(page_size).min(total_bytes))
}

pub(crate) fn sample_processes() -> Vec<SampledProcess> {
    let uid = unsafe { libc::getuid() };
    let now = Instant::now();
    let mut arguments = ProcArgs::default();
    let mut raw_rows = Vec::new();
    for pid in all_pids() {
        let Some(info) = short_info(pid) else {
            continue;
        };
        if info.pbsi_uid != uid {
            continue;
        }
        let pid_u32 = pid as u32;
        let Some(start) = start_time(pid_u32) else {
            continue;
        };
        let raw = arguments.read(pid);
        let command = raw.and_then(command_line).unwrap_or_default();
        let exe_name = command
            .split_whitespace()
            .next()
            .and_then(|first| Path::new(first).file_name())
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("process")
            .to_string();
        let session_tag = (info.pbsi_ppid == 1)
            .then(|| raw.and_then(|bytes| environment_value(bytes, SESSION_TAG)))
            .flatten();
        let memory_bytes = footprint_bytes(pid_u32).unwrap_or(0);
        let task_ns = task_cpu_ns(pid).unwrap_or(0);
        raw_rows.push((
            pid_u32,
            info.pbsi_ppid,
            start,
            task_ns,
            memory_bytes,
            command,
            exe_name,
            session_tag,
        ));
    }

    {
        let table: Vec<_> = raw_rows
            .iter()
            .map(|row| (row.0, row.1, row.5.as_str()))
            .collect();
        let mut commands =
            crate::acp::shared_codex_processes::shared_codex_commands(&table, |pid| {
                arguments
                    .read(pid as i32)
                    .and_then(|bytes| environment_value(bytes, SESSION_TAG))
            });
        for row in &mut raw_rows {
            if let Some(session) = commands.remove(&row.0) {
                row.7 = Some(session);
            }
        }
    }

    let mut prev = PREV_CPU.lock().unwrap_or_else(|e| e.into_inner());
    let ps_cpu = if prev.is_empty() {
        seed_ps_cpu_map()
    } else {
        HashMap::new()
    };

    let mut next_prev = HashMap::with_capacity(raw_rows.len());
    let mut result = Vec::with_capacity(raw_rows.len());
    for (pid, ppid, start, ns, memory_bytes, command, exe_name, session_tag) in raw_rows {
        let key = (pid, start);
        let cpu = if let Some(old) = prev.get(&key) {
            let dt = now.duration_since(old.at).as_secs_f64();
            if dt >= 0.05 && ns >= old.ns {
                let d_sec = (ns - old.ns) as f64 / 1_000_000_000.0;
                ((d_sec / dt) * 100.0).clamp(0.0, 6400.0)
            } else {
                ps_cpu.get(&pid).copied().unwrap_or(0.0)
            }
        } else {
            ps_cpu.get(&pid).copied().unwrap_or(0.0)
        };
        next_prev.insert(key, CpuSample { ns, at: now });
        result.push(SampledProcess {
            pid,
            ppid,
            start,
            cpu,
            memory_bytes,
            swap_bytes: 0,
            command,
            exe_name,
            session_tag,
        });
    }
    *prev = next_prev;
    result
}

pub(crate) fn inspect_tmpfs(_processes: &[SampledProcess]) -> Option<TmpfsInfo> {
    None
}

pub(crate) fn clean_safe_tmpfs(_processes: &[SampledProcess]) -> Result<CleanTmpResult, String> {
    Err("/tmp is not a RAM filesystem on macOS.".to_string())
}

fn seed_ps_cpu_map() -> HashMap<u32, f64> {
    let Ok(output) = Command::new("/bin/ps")
        .args(["-axo", "pid=,pcpu="])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse::<u32>().ok()?;
            let cpu = fields.next()?.parse::<f64>().ok()?;
            Some((pid, cpu))
        })
        .collect()
}

fn task_cpu_ns(pid: i32) -> Option<u64> {
    let info: libc::proc_taskinfo = pid_info(pid, libc::PROC_PIDTASKINFO)?;
    Some(info.pti_total_user.saturating_add(info.pti_total_system))
}

fn footprint_bytes(pid: u32) -> Option<u64> {
    #[repr(C)]
    #[derive(Default)]
    struct RusageInfoV0 {
        ri_uuid: [u8; 16],
        ri_user_time: u64,
        ri_system_time: u64,
        ri_pkg_idle_wkups: u64,
        ri_interrupt_wkups: u64,
        ri_pageins: u64,
        ri_wired_size: u64,
        ri_resident_size: u64,
        ri_phys_footprint: u64,
        ri_proc_start_abstime: u64,
        ri_proc_exit_abstime: u64,
    }
    unsafe extern "C" {
        fn proc_pid_rusage(
            pid: libc::c_int,
            flavor: libc::c_int,
            buffer: *mut libc::c_void,
        ) -> libc::c_int;
    }
    let mut info = RusageInfoV0::default();
    let status = unsafe {
        proc_pid_rusage(
            pid as libc::c_int,
            0,
            (&raw mut info).cast::<libc::c_void>(),
        )
    };
    (status == 0).then_some(info.ri_phys_footprint)
}

fn start_time(pid: u32) -> Option<u64> {
    let info: libc::proc_bsdinfo = pid_info(i32::try_from(pid).ok()?, libc::PROC_PIDTBSDINFO)?;
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

fn all_pids() -> Vec<i32> {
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
        pids.retain(|pid| *pid > 1);
        return pids;
    }
}

fn pid_info<T>(pid: i32, flavor: libc::c_int) -> Option<T> {
    let mut info: T = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<T>() as i32;
    let read = unsafe { libc::proc_pidinfo(pid, flavor, 0, (&mut info as *mut T).cast(), size) };
    (read == size).then_some(info)
}

fn short_info(pid: i32) -> Option<libc::proc_bsdshortinfo> {
    pid_info(pid, libc::PROC_PIDT_SHORTBSDINFO)
}

#[derive(Default)]
struct ProcArgs {
    buffer: Vec<u8>,
    size: usize,
}

impl ProcArgs {
    fn read(&mut self, pid: i32) -> Option<&[u8]> {
        if self.buffer.is_empty() {
            let mut argmax = 0_i32;
            let mut size = std::mem::size_of_val(&argmax);
            let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
            let result = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    mib.len() as u32,
                    (&mut argmax as *mut i32).cast(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if result != 0 || argmax <= 0 {
                return None;
            }
            self.buffer = vec![0; argmax as usize];
        }
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        self.size = self.buffer.len();
        let result = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as u32,
                self.buffer.as_mut_ptr().cast(),
                &mut self.size,
                std::ptr::null_mut(),
                0,
            )
        };
        (result == 0).then(|| &self.buffer[..self.size.min(self.buffer.len())])
    }
}

fn argv_and_env_start(bytes: &[u8]) -> Option<(Vec<String>, usize)> {
    let argc = i32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?);
    let mut offset = 4;
    offset += bytes.get(offset..)?.iter().position(|byte| *byte == 0)? + 1;
    while bytes.get(offset) == Some(&0) {
        offset += 1;
    }
    let mut argv = Vec::new();
    for _ in 0..argc.max(0) {
        let rest = bytes.get(offset..)?;
        let length = rest
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(rest.len());
        argv.push(String::from_utf8_lossy(&rest[..length]).into_owned());
        offset += length + 1;
    }
    Some((argv, offset))
}

fn command_line(bytes: &[u8]) -> Option<String> {
    let (argv, _) = argv_and_env_start(bytes)?;
    (!argv.is_empty()).then(|| argv.join(" ").replace(['\n', '\r', '\t'], " "))
}

fn environment_value(bytes: &[u8], name: &str) -> Option<String> {
    let (_, offset) = argv_and_env_start(bytes)?;
    let prefix = format!("{name}=");
    bytes
        .get(offset..)?
        .split(|byte| *byte == 0)
        .take_while(|entry| !entry.is_empty())
        .find_map(|entry| entry.strip_prefix(prefix.as_bytes()))
        .map(|value| String::from_utf8_lossy(value).into_owned())
}
