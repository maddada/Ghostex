//! How much room this computer has: processor, memory, storage, graphics card and power. Cheap
//! reads (well under a millisecond on Linux and macOS), so they can run every 15 seconds.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The graphics card needs a helper program, so it is read less often.
const GRAPHICS_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default)]
pub(crate) struct Readings {
    pub(crate) cpu_percent: Option<f64>,
    pub(crate) cores: usize,
    pub(crate) memory_total: u64,
    pub(crate) memory_free: u64,
    pub(crate) storage_total: Option<u64>,
    pub(crate) storage_free: Option<u64>,
    pub(crate) graphics: Vec<Graphics>,
    /// `None` when it can't be told.
    pub(crate) plugged_in: Option<bool>,
    pub(crate) battery_percent: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Graphics {
    pub(crate) name: String,
    pub(crate) memory: Option<(u64, u64)>,
}

impl Readings {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "cpuPercent": self.cpu_percent.map(|p| (p * 10.0).round() / 10.0),
            "cores": self.cores,
            "memoryTotalBytes": self.memory_total,
            "memoryFreeBytes": self.memory_free,
            "storageTotalBytes": self.storage_total,
            "storageFreeBytes": self.storage_free,
            "graphics": self.graphics.iter().map(|card| json!({
                "name": card.name,
                "freeBytes": card.memory.map(|(free, _)| free),
                "totalBytes": card.memory.map(|(_, total)| total),
            })).collect::<Vec<_>>(),
            "pluggedIn": self.plugged_in,
            "batteryPercent": self.battery_percent,
        })
    }
}

#[derive(Default)]
pub(super) struct Reader {
    ticks: Option<(u64, u64)>,
    graphics: Option<(Instant, Vec<Graphics>)>,
}

impl Reader {
    pub(super) fn read(&mut self) -> Readings {
        let memory = crate::resources::platform::read_system_memory();
        let (storage_free, storage_total) = match storage() {
            Some((free, total)) => (Some(free), Some(total)),
            None => (crate::computer_load::free_disk_bytes(), None),
        };
        let (plugged_in, battery_percent) = power();
        Readings {
            cpu_percent: self.cpu(),
            cores: std::thread::available_parallelism().map_or(1, usize::from),
            memory_total: memory.total_bytes,
            memory_free: memory.available_bytes,
            storage_total,
            storage_free,
            graphics: self.graphics(),
            plugged_in,
            battery_percent,
        }
    }

    /// How busy the processor was since the reading before.
    fn cpu(&mut self) -> Option<f64> {
        let now = cpu_ticks()?;
        let before = self.ticks.replace(now)?;
        let all = now.1.checked_sub(before.1).filter(|all| *all > 0)?;
        let busy = now.0.saturating_sub(before.0).min(all);
        Some(busy as f64 * 100.0 / all as f64)
    }

    fn graphics(&mut self) -> Vec<Graphics> {
        if let Some((at, cards)) = &self.graphics {
            if at.elapsed() < GRAPHICS_EVERY {
                return cards.clone();
            }
        }
        let cards = graphics_cards();
        self.graphics = Some((Instant::now(), cards.clone()));
        cards
    }
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = crate::platform::process::background_command(program);
    command.args(args);
    let output = crate::platform::process::run_bounded(
        command,
        crate::platform::process::RunLimits {
            timeout: Duration::from_secs(5),
            stdin: None,
            stdout: crate::platform::process::Keep::Head(1024 * 1024),
            stderr: crate::platform::process::Keep::Head(0),
        },
    )
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// NVIDIA cards, by the tool their driver installs.
#[cfg(not(target_os = "macos"))]
fn nvidia() -> Vec<Graphics> {
    let mebibytes = |text: &str| text.trim().parse::<u64>().ok().map(|n| n * 1024 * 1024);
    run(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.free,memory.total",
            "--format=csv,noheader,nounits",
        ],
    )
    .into_iter()
    .flat_map(|text| {
        text.lines()
            .filter_map(|line| {
                let mut parts = line.split(',');
                let name = parts.next()?.trim();
                let name = name
                    .trim_start_matches("NVIDIA ")
                    .trim_start_matches("GeForce ")
                    .to_string();
                let memory = mebibytes(parts.next()?).zip(mebibytes(parts.next()?));
                Some(Graphics { name, memory })
            })
            .collect::<Vec<_>>()
    })
    .collect()
}

#[cfg(unix)]
fn storage() -> Option<(u64, u64)> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from)?;
    let stat = rustix::fs::statvfs(&home).ok()?;
    Some((stat.f_bavail * stat.f_frsize, stat.f_blocks * stat.f_frsize))
}

#[cfg(windows)]
fn storage() -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    let home: Vec<u16> = std::env::var_os("USERPROFILE")?
        .encode_wide()
        .chain(Some(0))
        .collect();
    let (mut free, mut total) = (0u64, 0u64);
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            home.as_ptr(),
            &mut free,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some((free, total))
}

/// `(busy, all)` processor ticks since the start.
#[cfg(target_os = "linux")]
fn cpu_ticks() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let ticks: Vec<u64> = text
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        // user nice system idle iowait irq softirq steal; guest time is already in user.
        .take(8)
        .filter_map(|n| n.parse().ok())
        .collect();
    let all: u64 = ticks.iter().sum();
    let idle = ticks.get(3)? + ticks.get(4)?;
    Some((all - idle, all))
}

#[cfg(target_os = "macos")]
fn cpu_ticks() -> Option<(u64, u64)> {
    /// `HOST_CPU_LOAD_INFO`: user, system, idle and nice ticks.
    const HOST_CPU_LOAD_INFO: i32 = 3;
    let mut ticks = [0u32; 4];
    let mut count = 4;
    #[allow(deprecated)]
    let status = unsafe {
        libc::host_statistics64(
            libc::mach_host_self(),
            HOST_CPU_LOAD_INFO,
            ticks.as_mut_ptr().cast(),
            &mut count,
        )
    };
    if status != libc::KERN_SUCCESS {
        return None;
    }
    let all = ticks.iter().map(|t| u64::from(*t)).sum::<u64>();
    Some((all - u64::from(ticks[2]), all))
}

#[cfg(windows)]
fn cpu_ticks() -> Option<(u64, u64)> {
    use windows_sys::Win32::Foundation::FILETIME;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut idle, mut kernel, mut user) = (zero, zero, zero);
    let ok = unsafe {
        windows_sys::Win32::System::Threading::GetSystemTimes(&mut idle, &mut kernel, &mut user)
    };
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    // Kernel time includes idle time.
    let all = ticks(kernel) + ticks(user);
    (ok != 0).then(|| (all - ticks(idle), all))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn cpu_ticks() -> Option<(u64, u64)> {
    None
}

#[cfg(target_os = "linux")]
fn graphics_cards() -> Vec<Graphics> {
    let mut cards = if Path::new("/proc/driver/nvidia/version").exists() {
        nvidia()
    } else {
        Vec::new()
    };
    // AMD's driver says how much memory a card has and uses.
    for entry in std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
    {
        let device = entry.path().join("device");
        let read = |name: &str| {
            std::fs::read_to_string(device.join(name))
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()
        };
        let is_card = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix("card"))
            .is_some_and(|number| number.bytes().all(|b| b.is_ascii_digit()));
        if !is_card {
            continue;
        }
        if let (Some(total), Some(used)) = (read("mem_info_vram_total"), read("mem_info_vram_used"))
        {
            cards.push(Graphics {
                name: "AMD".to_string(),
                memory: Some((total.saturating_sub(used), total)),
            });
        }
    }
    cards
}

#[cfg(target_os = "linux")]
use std::path::Path;

/// A Mac's own graphics share its memory.
#[cfg(target_os = "macos")]
fn graphics_cards() -> Vec<Graphics> {
    vec![Graphics {
        name: "Built in".to_string(),
        memory: None,
    }]
}

#[cfg(windows)]
fn graphics_cards() -> Vec<Graphics> {
    nvidia()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn graphics_cards() -> Vec<Graphics> {
    Vec::new()
}

/// Whether it is plugged in, and the battery's charge when it has one.
#[cfg(target_os = "linux")]
fn power() -> (Option<bool>, Option<u8>) {
    let mut battery = None;
    let mut discharging = false;
    for entry in std::fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .flatten()
    {
        let read = |name: &str| {
            std::fs::read_to_string(entry.path().join(name))
                .map(|text| text.trim().to_string())
                .unwrap_or_default()
        };
        // A mouse's or headset's battery has scope "Device".
        if read("type") != "Battery" || read("scope") == "Device" {
            continue;
        }
        battery = battery.or_else(|| read("capacity").parse().ok());
        discharging |= read("status") == "Discharging";
    }
    (Some(!discharging), battery)
}

#[cfg(target_os = "macos")]
fn power() -> (Option<bool>, Option<u8>) {
    let Some(text) = run("/usr/bin/pmset", &["-g", "batt"]) else {
        return (None, None);
    };
    let percent = text
        .lines()
        .find(|line| line.contains("InternalBattery"))
        .and_then(|line| {
            line.split('%')
                .next()?
                .split_whitespace()
                .last()?
                .parse()
                .ok()
        });
    (Some(text.contains("'AC Power'")), percent)
}

#[cfg(windows)]
fn power() -> (Option<bool>, Option<u8>) {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return (None, None);
    }
    /// The flag of a computer without a battery.
    const NO_BATTERY: u8 = 128;
    let plugged_in = match status.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let has_battery = status.BatteryFlag & NO_BATTERY == 0 && status.BatteryFlag != 255;
    (
        plugged_in,
        (has_battery && status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent),
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn power() -> (Option<bool>, Option<u8>) {
    (None, None)
}
