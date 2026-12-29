//! OS-specific [`ProcessInspector`] implementations for Linux, macOS and Windows.

use super::ProcessInspector;
#[cfg(windows)]
use super::{attach_target, split_windows_command_line};
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
use super::{attach_target_from_args, claude_argv_tail, is_claude_version_path};
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::fs;

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) struct OsInspector;

#[cfg(any(target_os = "linux", target_os = "android"))]
impl OsInspector {
    pub(super) fn new() -> Self {
        Self
    }

    fn stat_state_ppid_and_starttime(pid: u32) -> Option<(char, u32, u64)> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after_name = &stat[stat.rfind(')')? + 1..];
        let mut fields = after_name.split_whitespace();
        let state = fields.next()?.chars().next()?;
        let ppid = fields.next()?.parse::<u32>().ok()?;
        // Field 22 (`starttime`) is 18 whitespace tokens after `ppid` (index 19 after `)`).
        let starttime = fields.nth(17)?.parse::<u64>().ok()?;
        Some((state, ppid, starttime))
    }

    fn boot_time_secs() -> Option<u64> {
        let stat = fs::read_to_string("/proc/stat").ok()?;
        stat.lines()
            .find_map(|line| line.strip_prefix("btime "))
            .and_then(|value| value.trim().parse::<u64>().ok())
    }

    fn clock_ticks_per_sec() -> Option<u64> {
        // SAFETY: `sysconf(_SC_CLK_TCK)` has no preconditions.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        u64::try_from(hz).ok().filter(|value| *value > 0)
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn process_started_at_ms(pid: u32) -> Option<i64> {
    let (state, _, ticks) = OsInspector::stat_state_ppid_and_starttime(pid)?;
    if state == 'Z' {
        return None;
    }
    let boot_secs = OsInspector::boot_time_secs()?;
    let hz = OsInspector::clock_ticks_per_sec()?;
    let seconds = boot_secs.checked_add(ticks / hz)?;
    i64::try_from(seconds).ok()?.checked_mul(1_000)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn viewer_still_alive(pid: u32, expected_start_ms: Option<i64>) -> bool {
    if pid <= 1 {
        return false;
    }
    // SAFETY: signal 0 only checks whether `pid` exists and is reachable.
    if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 {
        return false;
    }
    let Some((state, _, _)) = OsInspector::stat_state_ppid_and_starttime(pid) else {
        return false;
    };
    if state == 'Z' {
        return false;
    }
    match expected_start_ms {
        Some(expected) => process_started_at_ms(pid) == Some(expected),
        None => true,
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl ProcessInspector for OsInspector {
    fn current_pid(&self) -> u32 {
        std::process::id()
    }

    fn parent(&self, pid: u32) -> Option<u32> {
        let (_, ppid, _) = Self::stat_state_ppid_and_starttime(pid)?;
        (ppid > 1 && ppid != pid).then_some(ppid)
    }

    fn executable_stem(&self, pid: u32) -> Option<String> {
        if self
            .executable_path(pid)
            .is_some_and(|path| is_claude_version_path(&path))
        {
            return Some("claude".to_string());
        }
        let comm = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        Some(comm.trim().to_string())
    }

    fn executable_path(&self, pid: u32) -> Option<String> {
        let path = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        Some(path.to_string_lossy().into_owned())
    }

    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        let raw = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let args: Vec<String> = raw
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
        (!args.is_empty()).then_some(args)
    }

    fn environment(&self, pid: u32) -> Option<Vec<(String, String)>> {
        use std::io::Read;
        let mut bytes = Vec::new();
        fs::File::open(format!("/proc/{pid}/environ"))
            .ok()?
            .take(4 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(parse_nul_environment(&bytes))
    }

    fn is_alive(&self, pid: u32, _proc_start: Option<&str>) -> bool {
        if pid <= 1 {
            return false;
        }
        // SAFETY: signal 0 only checks whether `pid` exists and is reachable.
        if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 {
            return false;
        }
        Self::stat_state_ppid_and_starttime(pid).is_none_or(|(state, _, _)| state != 'Z')
    }

    fn process_started_at_ms(&self, pid: u32) -> Option<i64> {
        process_started_at_ms(pid)
    }

    fn claude_attach_candidates(&self) -> Vec<(u32, Vec<String>)> {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: `getuid` has no preconditions.
        let own_uid = unsafe { libc::getuid() };
        let Ok(entries) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(meta) = fs::metadata(entry.path()) else {
                continue;
            };
            if meta.uid() != own_uid {
                continue;
            }
            if Self::stat_state_ppid_and_starttime(pid).is_some_and(|(state, _, _)| state == 'Z') {
                continue;
            }
            let Some(argv) = self.arguments(pid) else {
                continue;
            };
            if !argv.iter().skip(1).any(|arg| arg == "attach") {
                continue;
            }
            let tail = claude_argv_tail(&argv, None).or_else(|| {
                let exe = self.executable_path(pid);
                claude_argv_tail(&argv, exe.as_deref())
            });
            if tail.and_then(attach_target_from_args).is_some() {
                out.push((pid, argv));
            }
        }
        out
    }
}

#[cfg(target_os = "macos")]
pub(super) struct OsInspector;

#[cfg(target_os = "macos")]
impl OsInspector {
    pub(super) fn new() -> Self {
        Self
    }

    fn pid_info<T>(pid: i32, flavor: libc::c_int) -> Option<T> {
        let mut info: T = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<T>() as i32;
        let read =
            unsafe { libc::proc_pidinfo(pid, flavor, 0, (&mut info as *mut T).cast(), size) };
        (read == size).then_some(info)
    }

    fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
        Self::pid_info(i32::try_from(pid).ok()?, libc::PROC_PIDTBSDINFO)
    }

    fn short_info(pid: i32) -> Option<libc::proc_bsdshortinfo> {
        Self::pid_info(pid, libc::PROC_PIDT_SHORTBSDINFO)
    }

    fn procargs_raw(pid: u32, buffer: &mut Vec<u8>) -> Option<usize> {
        let pid = i32::try_from(pid).ok().filter(|p| *p > 0)?;
        if buffer.is_empty() {
            let mut argmax = 0_i32;
            let mut size = std::mem::size_of_val(&argmax);
            let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
            let rc = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    mib.len() as u32,
                    (&mut argmax as *mut i32).cast(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc != 0 || argmax <= 0 {
                return None;
            }
            buffer.resize(argmax as usize, 0);
        }
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size = buffer.len();
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as u32,
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc == 0 && size >= 4).then_some(size)
    }

    fn parse_procargs(bytes: &[u8]) -> Option<(Vec<String>, &[u8])> {
        let argc = i32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?);
        if argc <= 0 {
            return None;
        }
        let mut offset = 4;
        offset += bytes.get(offset..)?.iter().position(|b| *b == 0)? + 1;
        while bytes.get(offset) == Some(&0) {
            offset += 1;
        }
        let mut argv = Vec::with_capacity((argc as usize).min(64));
        for _ in 0..argc {
            let len = bytes.get(offset..)?.iter().position(|b| *b == 0)?;
            argv.push(String::from_utf8_lossy(&bytes[offset..offset + len]).into_owned());
            offset += len + 1;
        }
        Some((argv, bytes.get(offset..).unwrap_or(&[])))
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
            pids.retain(|pid| *pid > 0);
            return pids;
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn process_started_at_ms(pid: u32) -> Option<i64> {
    const MACOS_SZOMB: u32 = 5;
    if pid <= 1 {
        return None;
    }
    let info = OsInspector::bsd_info(pid)?;
    if info.pbi_status == MACOS_SZOMB {
        return None;
    }
    i64::try_from(info.pbi_start_tvsec).ok()?.checked_mul(1_000)
}

#[cfg(target_os = "macos")]
pub(super) fn viewer_still_alive(pid: u32, expected_start_ms: Option<i64>) -> bool {
    const MACOS_SZOMB: u32 = 5;
    if pid <= 1 {
        return false;
    }
    let Some(info) = OsInspector::bsd_info(pid) else {
        return false;
    };
    if info.pbi_status == MACOS_SZOMB {
        return false;
    }
    match expected_start_ms {
        Some(expected) => {
            i64::try_from(info.pbi_start_tvsec)
                .ok()
                .and_then(|s| s.checked_mul(1_000))
                == Some(expected)
        }
        None => true,
    }
}

#[cfg(target_os = "macos")]
impl ProcessInspector for OsInspector {
    fn current_pid(&self) -> u32 {
        std::process::id()
    }

    fn parent(&self, pid: u32) -> Option<u32> {
        const MACOS_SZOMB: u32 = 5;
        let info = Self::bsd_info(pid)?;
        if info.pbi_status == MACOS_SZOMB {
            return None;
        }
        let ppid = info.pbi_ppid;
        (ppid > 1 && ppid != pid).then_some(ppid)
    }

    fn executable_stem(&self, pid: u32) -> Option<String> {
        if self
            .executable_path(pid)
            .is_some_and(|path| is_claude_version_path(&path))
        {
            return Some("claude".to_string());
        }
        let info = Self::bsd_info(pid)?;
        let bytes: Vec<u8> = info
            .pbi_comm
            .iter()
            .take_while(|b| **b != 0)
            .map(|b| *b as u8)
            .collect();
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn executable_path(&self, pid: u32) -> Option<String> {
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let len = unsafe {
            libc::proc_pidpath(
                pid as libc::c_int,
                path.as_mut_ptr().cast(),
                path.len() as u32,
            )
        };
        (len > 0).then(|| String::from_utf8_lossy(&path[..len as usize]).into_owned())
    }

    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        let mut buf = Vec::new();
        let size = Self::procargs_raw(pid, &mut buf)?;
        Self::parse_procargs(&buf[..size]).map(|(argv, _)| argv)
    }

    fn environment(&self, pid: u32) -> Option<Vec<(String, String)>> {
        let mut buf = Vec::new();
        let size = Self::procargs_raw(pid, &mut buf)?;
        let (_, env_bytes) = Self::parse_procargs(&buf[..size])?;
        Some(parse_nul_environment(env_bytes))
    }

    fn is_alive(&self, pid: u32, _proc_start: Option<&str>) -> bool {
        const MACOS_SZOMB: u32 = 5;
        pid > 1 && Self::bsd_info(pid).is_some_and(|info| info.pbi_status != MACOS_SZOMB)
    }

    fn process_started_at_ms(&self, pid: u32) -> Option<i64> {
        process_started_at_ms(pid)
    }

    fn claude_attach_candidates(&self) -> Vec<(u32, Vec<String>)> {
        const MACOS_SZOMB: u32 = 5;
        let own_uid = unsafe { libc::getuid() };
        let mut buf = Vec::new();
        let mut out = Vec::new();
        for pid in Self::all_pids() {
            let Some(short) = Self::short_info(pid) else {
                continue;
            };
            if short.pbsi_uid != own_uid || short.pbsi_status == MACOS_SZOMB {
                continue;
            }
            let Ok(pid_u32) = u32::try_from(pid) else {
                continue;
            };
            let Some(size) = Self::procargs_raw(pid_u32, &mut buf) else {
                continue;
            };
            let Some((argv, _)) = Self::parse_procargs(&buf[..size]) else {
                continue;
            };
            if !argv.iter().skip(1).any(|arg| arg == "attach") {
                continue;
            }
            let tail = claude_argv_tail(&argv, None).or_else(|| {
                let exe = self.executable_path(pid_u32);
                claude_argv_tail(&argv, exe.as_deref())
            });
            if tail.and_then(attach_target_from_args).is_some() {
                out.push((pid_u32, argv));
            }
        }
        out
    }
}

#[cfg(windows)]
pub(super) struct OsInspector {
    rows: std::collections::HashMap<u32, (u32, String)>,
}

#[cfg(windows)]
impl OsInspector {
    pub(super) fn new() -> Self {
        use std::mem::{size_of, zeroed};
        use windows_sys::Win32::{
            Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
            System::Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
        };
        let mut rows = std::collections::HashMap::new();
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Self { rows };
            }
            let mut entry: PROCESSENTRY32W = zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut found = Process32FirstW(snapshot, &mut entry) != 0;
            while found {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|u| *u == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
                rows.insert(entry.th32ProcessID, (entry.th32ParentProcessID, exe));
                found = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        Self { rows }
    }

    fn open_handle(pid: u32, access: u32) -> Option<windows_sys::Win32::Foundation::HANDLE> {
        if pid == 0 {
            return None;
        }
        let handle = unsafe { windows_sys::Win32::System::Threading::OpenProcess(access, 0, pid) };
        (!handle.is_null()).then_some(handle)
    }

    fn created_filetime(pid: u32) -> Option<u64> {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, FILETIME},
            System::Threading::{GetProcessTimes, PROCESS_QUERY_LIMITED_INFORMATION},
        };
        let handle = Self::open_handle(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut times: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [creation, exit, kernel, user] = &mut times;
        let ok = unsafe { GetProcessTimes(handle, creation, exit, kernel, user) } != 0;
        unsafe { CloseHandle(handle) };
        ok.then(|| ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64)
    }

    fn command_line(pid: u32) -> Option<String> {
        use windows_sys::{
            Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
            Win32::{
                Foundation::{CloseHandle, UNICODE_STRING},
                System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
            },
        };
        let handle = Self::open_handle(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut length = 0u32;
        unsafe {
            NtQueryInformationProcess(
                handle,
                ProcessCommandLineInformation,
                std::ptr::null_mut(),
                0,
                &mut length,
            );
        }
        if (length as usize) < std::mem::size_of::<UNICODE_STRING>() {
            unsafe { CloseHandle(handle) };
            return None;
        }
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut length,
            )
        };
        unsafe { CloseHandle(handle) };
        if status < 0 {
            return None;
        }
        let text = unsafe { &*(buffer.as_ptr() as *const UNICODE_STRING) };
        if text.Buffer.is_null() || text.Length == 0 {
            return Some(String::new());
        }
        let units = unsafe { std::slice::from_raw_parts(text.Buffer, text.Length as usize / 2) };
        Some(String::from_utf16_lossy(units))
    }

    /// Reads the target process's environment block from its PEB. Windows 64-bit LLP64 (`x86_64`
    /// and `aarch64`) share identical `PEB` (`+0x20` `ProcessParameters`) and
    /// `RTL_USER_PROCESS_PARAMETERS` (`+0x80` `Environment`, `+0x3F0` `EnvironmentSize`) offsets,
    /// matching `server/src/accounts/process_login.rs`.
    #[cfg(target_pointer_width = "64")]
    fn peb_environment(pid: u32) -> Option<Vec<u8>> {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows_sys::{
            Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation},
            Win32::{
                Foundation::CloseHandle,
                System::{
                    Diagnostics::Debug::ReadProcessMemory,
                    Threading::{PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ},
                },
            },
        };
        #[repr(C)]
        #[allow(dead_code)]
        struct BasicInformation {
            exit_status: i32,
            peb_base_address: usize,
            affinity_mask: usize,
            base_priority: i32,
            unique_process_id: usize,
            inherited_from_unique_process_id: usize,
        }
        let handle = Self::open_handle(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ)?;
        let read = |address: usize, buf: &mut [u8]| {
            let mut n = 0usize;
            let ok = unsafe {
                ReadProcessMemory(
                    handle,
                    address as *const c_void,
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    &mut n,
                )
            };
            ok != 0 && n == buf.len()
        };
        let read_ptr = |address: usize| {
            let mut bytes = [0u8; size_of::<usize>()];
            read(address, &mut bytes).then(|| usize::from_ne_bytes(bytes))
        };
        let mut info: BasicInformation = unsafe { std::mem::zeroed() };
        let mut length = 0u32;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                ProcessBasicInformation,
                (&mut info as *mut BasicInformation).cast(),
                size_of::<BasicInformation>() as u32,
                &mut length,
            )
        };
        let result = (|| {
            if status < 0 || info.peb_base_address == 0 {
                return None;
            }
            let params = read_ptr(info.peb_base_address + 0x20)?;
            let env_ptr = read_ptr(params + 0x80)?;
            let size = read_ptr(params + 0x3F0)?.min(4 * 1024 * 1024);
            if env_ptr == 0 || size == 0 {
                return None;
            }
            let mut block = vec![0u8; size & !1];
            if !read(env_ptr, &mut block) {
                return None;
            }
            let units: Vec<u16> = block
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let mut bytes = Vec::new();
            for entry in units.split(|u| *u == 0).take_while(|e| !e.is_empty()) {
                bytes.extend_from_slice(String::from_utf16_lossy(entry).as_bytes());
                bytes.push(0);
            }
            Some(bytes)
        })();
        unsafe { CloseHandle(handle) };
        result
    }

    #[cfg(not(target_pointer_width = "64"))]
    fn peb_environment(_pid: u32) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(windows)]
pub(super) fn process_started_at_ms(pid: u32) -> Option<i64> {
    const UNIX_EPOCH_AS_FILETIME_MS: i64 = 11_644_473_600_000;
    let filetime = OsInspector::created_filetime(pid)?;
    Some((filetime / 10_000) as i64 - UNIX_EPOCH_AS_FILETIME_MS)
}

#[cfg(windows)]
pub(super) fn viewer_still_alive(pid: u32, expected_start_ms: Option<i64>) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    const STILL_ACTIVE: u32 = 259;
    let Some(handle) = OsInspector::open_handle(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return false;
    };
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) } != 0;
    unsafe { CloseHandle(handle) };
    if !ok || code != STILL_ACTIVE {
        return false;
    }
    match expected_start_ms {
        Some(expected) => process_started_at_ms(pid) == Some(expected),
        None => true,
    }
}

#[cfg(windows)]
impl ProcessInspector for OsInspector {
    fn current_pid(&self) -> u32 {
        std::process::id()
    }

    fn parent(&self, pid: u32) -> Option<u32> {
        let (parent, _) = self.rows.get(&pid)?;
        let parent = *parent;
        if parent == 0 || parent == pid || !self.rows.contains_key(&parent) {
            return None;
        }
        (Self::created_filetime(parent)? <= Self::created_filetime(pid)?).then_some(parent)
    }

    fn executable_stem(&self, pid: u32) -> Option<String> {
        let (_, exe) = self.rows.get(&pid)?;
        Some(exe.strip_suffix(".exe").unwrap_or(exe).to_string())
    }

    fn executable_path(&self, pid: u32) -> Option<String> {
        self.arguments(pid).and_then(|argv| argv.into_iter().next())
    }

    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        let cmd = Self::command_line(pid)?;
        let args = split_windows_command_line(&cmd);
        (!args.is_empty()).then_some(args)
    }

    fn environment(&self, pid: u32) -> Option<Vec<(String, String)>> {
        Self::peb_environment(pid).map(|bytes| parse_nul_environment(&bytes))
    }

    fn is_alive(&self, pid: u32, proc_start: Option<&str>) -> bool {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{GetExitCodeProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        };
        const STILL_ACTIVE: u32 = 259;
        let Some(handle) = Self::open_handle(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
            return false;
        };
        let mut code = 0u32;
        let ok = unsafe { GetExitCodeProcess(handle, &mut code) } != 0;
        unsafe { CloseHandle(handle) };
        if !ok || code != STILL_ACTIVE {
            return false;
        }
        match proc_start.and_then(|s| s.trim().parse::<u64>().ok()) {
            Some(expected) => Self::created_filetime(pid) == Some(expected),
            None => true,
        }
    }

    fn process_started_at_ms(&self, pid: u32) -> Option<i64> {
        process_started_at_ms(pid)
    }

    fn claude_attach_candidates(&self) -> Vec<(u32, Vec<String>)> {
        let mut out = Vec::new();
        for (&pid, (_, exe)) in &self.rows {
            let lower = exe.to_ascii_lowercase();
            let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
            if !matches!(stem, "claude" | "openclaude" | "node" | "bun") {
                continue;
            }
            let Some(argv) = self.arguments(pid) else {
                continue;
            };
            if attach_target(&argv).is_some() {
                out.push((pid, argv));
            }
        }
        out
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
pub(super) fn process_started_at_ms(_pid: u32) -> Option<i64> {
    None
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
pub(super) fn viewer_still_alive(_pid: u32, _expected_start_ms: Option<i64>) -> bool {
    false
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
pub(super) struct OsInspector;

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
impl OsInspector {
    pub(super) fn new() -> Self {
        Self
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    windows
)))]
impl ProcessInspector for OsInspector {
    fn current_pid(&self) -> u32 {
        std::process::id()
    }
    fn parent(&self, _pid: u32) -> Option<u32> {
        None
    }
    fn executable_stem(&self, _pid: u32) -> Option<String> {
        None
    }
    fn executable_path(&self, _pid: u32) -> Option<String> {
        None
    }
    fn arguments(&self, _pid: u32) -> Option<Vec<String>> {
        None
    }
    fn environment(&self, _pid: u32) -> Option<Vec<(String, String)>> {
        None
    }
    fn is_alive(&self, _pid: u32, _proc_start: Option<&str>) -> bool {
        false
    }
    fn claude_attach_candidates(&self) -> Vec<(u32, Vec<String>)> {
        Vec::new()
    }
}

#[cfg_attr(
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        windows,
        test
    )),
    allow(dead_code)
)]
fn parse_nul_environment(bytes: &[u8]) -> Vec<(String, String)> {
    bytes
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let split = entry.iter().position(|byte| *byte == b'=')?;
            (split > 0).then(|| {
                (
                    String::from_utf8_lossy(&entry[..split]).into_owned(),
                    String::from_utf8_lossy(&entry[split + 1..]).into_owned(),
                )
            })
        })
        .collect()
}
