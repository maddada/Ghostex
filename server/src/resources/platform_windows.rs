//! Windows system memory (`GlobalMemoryStatusEx`) and per-process resident private working set
//! (`PROCESS_MEMORY_COUNTERS_EX2.PrivateWorkingSetSize`, falling back to `WorkingSetSize`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::model::{CleanTmpResult, SampledProcess, SystemMemory, TmpfsInfo};

struct CpuSample {
    hns: u64,
    at: Instant,
}

static PREV_CPU: LazyLock<Mutex<HashMap<(u32, u64), CpuSample>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn memory_metric_name() -> &'static str {
    "private_working_set"
}

pub(crate) fn read_system_memory() -> SystemMemory {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return SystemMemory::default();
    }
    let total_bytes = status.ullTotalPhys;
    let available_bytes = status.ullAvailPhys;
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    // `ullTotalPageFile` / `ullAvailPageFile` report commit limits rather than disk pagefile
    // occupancy, so leave swap at 0 rather than fabricating swap numbers from commit charge.
    SystemMemory {
        total_bytes,
        available_bytes,
        used_bytes,
        swap_total_bytes: 0,
        swap_used_bytes: 0,
        tmpfs_is_ram: false,
        tmpfs_used_bytes: 0,
        tmpfs_total_bytes: 0,
    }
}

pub(crate) fn sample_processes() -> Vec<SampledProcess> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let now = Instant::now();
    let mut raw_rows = Vec::new();
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while ok {
        let pid = entry.th32ProcessID;
        if pid > 4 {
            let ppid = entry.th32ParentProcessID;
            let fallback_name = wide_nul_to_string(&entry.szExeFile);
            if let Some((start, cpu_hns, resident_bytes, full_path)) = inspect_windows_process(pid)
            {
                let command = full_path.unwrap_or_else(|| fallback_name.clone());
                let exe_name = Path::new(&command)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| !n.is_empty())
                    .unwrap_or(&fallback_name)
                    .to_string();
                raw_rows.push((pid, ppid, start, cpu_hns, resident_bytes, command, exe_name));
            }
        }
        ok = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe { CloseHandle(snapshot) };
    // Read after every process's CPU time, so a lifetime average can only come out a touch low.
    let now_filetime = current_filetime();

    let mut prev = PREV_CPU.lock().unwrap_or_else(|e| e.into_inner());
    let mut next_prev = HashMap::with_capacity(raw_rows.len());
    let mut result = Vec::with_capacity(raw_rows.len());
    for (pid, ppid, start, hns, memory_bytes, command, exe_name) in raw_rows {
        let key = (pid, start);
        let cpu = match prev.get(&key) {
            Some(old) if now.duration_since(old.at).as_secs_f64() >= 0.05 && hns >= old.hns => {
                let dt = now.duration_since(old.at).as_secs_f64();
                let d_sec = (hns - old.hns) as f64 / 10_000_000.0;
                ((d_sec / dt) * 100.0).clamp(0.0, 6400.0)
            }
            _ => lifetime_cpu_percent(hns, start, now_filetime),
        };
        next_prev.insert(key, CpuSample { hns, at: now });
        result.push(SampledProcess {
            pid,
            ppid,
            start,
            cpu,
            memory_bytes,
            swap_bytes: 0,
            command,
            exe_name,
            session_tag: None,
        });
    }
    *prev = next_prev;
    result
}

pub(crate) fn inspect_tmpfs(_processes: &[SampledProcess]) -> Option<TmpfsInfo> {
    None
}

pub(crate) fn clean_safe_tmpfs(_processes: &[SampledProcess]) -> Result<CleanTmpResult, String> {
    Err("/tmp is not a RAM filesystem on Windows.".to_string())
}

/// CDXC:Resources 2026-12-18 WHY: a process the sampler has not seen before (every process on the first snapshot after gxserver starts) has no previous CPU time to diff against, so it read 0% and the first `ghostex resources` on Windows showed 0% on every row. Linux and macOS seed that first reading from `ps`'s lifetime average; Windows computes the same average from the process's creation time and its total kernel and user time.
fn lifetime_cpu_percent(cpu_hns: u64, creation_filetime: u64, now_filetime: u64) -> f64 {
    if creation_filetime == 0 || now_filetime <= creation_filetime {
        return 0.0;
    }
    let elapsed_hns = (now_filetime - creation_filetime) as f64;
    // Under half a second of life gives a noisy average; the next sample diffs it properly.
    if elapsed_hns < 5_000_000.0 {
        return 0.0;
    }
    ((cpu_hns as f64 / elapsed_hns) * 100.0).clamp(0.0, 6400.0)
}

/// Now as a FILETIME value (100 ns ticks since 1601-01-01), the clock `GetProcessTimes` reports
/// creation times in.
fn current_filetime() -> u64 {
    const UNIX_EPOCH_AS_FILETIME: u64 = 116_444_736_000_000_000;
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    UNIX_EPOCH_AS_FILETIME.saturating_add((since_unix.as_nanos() / 100) as u64)
}

fn filetime_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn wide_nul_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn inspect_windows_process(pid: u32) -> Option<(u64, u64, u64, Option<String>)> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut creation = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut kernel = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut user = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let times_ok =
        unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) } != 0;
    // Prefer resident `PrivateWorkingSetSize` (Windows 10 2004+ / 11) so committed-but-unmapped
    // virtual allocations aren't counted as physical RAM; fall back to resident `WorkingSetSize`.
    let mut counters_ex2: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    counters_ex2.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let resident_bytes = if unsafe {
        K32GetProcessMemoryInfo(
            handle,
            (&mut counters_ex2 as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            counters_ex2.cb,
        )
    } != 0
    {
        Some(counters_ex2.PrivateWorkingSetSize as u64)
    } else {
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if unsafe { K32GetProcessMemoryInfo(handle, &mut counters, counters.cb) } != 0 {
            Some(counters.WorkingSetSize as u64)
        } else {
            None
        }
    };
    let mut path_buf = vec![0_u16; 1024];
    let mut path_len = path_buf.len() as u32;
    let full_path =
        if unsafe { QueryFullProcessImageNameW(handle, 0, path_buf.as_mut_ptr(), &mut path_len) }
            != 0
            && path_len > 0
        {
            Some(String::from_utf16_lossy(&path_buf[..path_len as usize]))
        } else {
            None
        };
    unsafe { CloseHandle(handle) };
    let memory_bytes = resident_bytes?;
    let start = if times_ok { filetime_u64(creation) } else { 0 };
    let cpu_hns = if times_ok {
        filetime_u64(kernel).saturating_add(filetime_u64(user))
    } else {
        0
    };
    Some((start, cpu_hns, memory_bytes, full_path))
}
