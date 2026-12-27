//! This computer's own name and its system's logo. The name is the one it goes by everywhere in
//! Ghostex: its computer tab in the sidebar, the chat's where pill and Session details, menus,
//! Settings and messages. Its own file so the app, the web build and the modal preview binary can
//! all include it.
//!
//! CDXC:RemoteMachines 2026-11-19 DECISION:
//! User: "use the computer's own chosen display name wherever one exists ..., falling back to the
//! host name". It reads what gxserver hands phones and other computers
//! (`read_computer_name` in server/src/remote_access/identity.rs): the name given in the system
//! first (macOS `ComputerName`, Linux `/etc/machine-info`'s `PRETTY_HOSTNAME`, Windows'
//! `COMPUTERNAME`), else the host name without its domain. The web build has no system to ask: the
//! page is told the name of the computer serving it by its handshake (`set_served_computer_name`),
//! and says nothing until then, so the chat names it from gxserver's own answer.

/// The name of the computer the app runs on (or, in the web build, the one serving the page).
pub(crate) fn local_computer_name() -> String {
    #[cfg(ghostex_web)]
    {
        SERVED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
    #[cfg(not(ghostex_web))]
    {
        static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        NAME.get_or_init(read_name).clone()
    }
}

#[cfg(ghostex_web)]
static SERVED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// The web page's computer, from its handshake (`machineLabel`).
#[cfg(ghostex_web)]
pub(crate) fn set_served_computer_name(name: &str) {
    *SERVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = name.trim().to_string();
}

/// The logo (an id in gx-core computer_icons.rs) of the system the app runs on, a Linux
/// distribution's own where there is one; in the web build the serving computer's, once known.
pub(crate) fn system_logo() -> Option<&'static str> {
    if let Ok(v) = std::env::var("W1285_SYSTEM") { return Some(Box::leak(v.into_boxed_str())); }
    #[cfg(ghostex_web)]
    {
        *SERVED_LOGO
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    #[cfg(target_os = "macos")]
    #[cfg(not(ghostex_web))]
    {
        Some("apple")
    }
    #[cfg(target_os = "windows")]
    #[cfg(not(ghostex_web))]
    {
        Some("windows")
    }
    #[cfg(not(any(ghostex_web, target_os = "macos", target_os = "windows")))]
    {
        static LOGO: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
        Some(LOGO.get_or_init(|| {
            let release = std::fs::read_to_string("/etc/os-release")
                .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
                .unwrap_or_default();
            ghostex_gx_core::computer_icons::linux_distribution_logo_from_os_release(&release)
        }))
    }
}

/// [`system_logo`]'s drawing; a plain screen while the web page doesn't know it.
pub(crate) fn system_icon() -> &'static str {
    system_logo()
        .and_then(ghostex_gx_core::computer_icons::system_logo_asset)
        .unwrap_or("modals/settings/device-desktop.svg")
}

#[cfg(ghostex_web)]
static SERVED_LOGO: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

/// The web page's computer, from its gxserver's `/api/computerIcon` (`logo`; an older one says only
/// its `platform`).
#[cfg(ghostex_web)]
pub(crate) fn set_served_system_logo(logo: Option<&str>, platform: Option<&str>) {
    use ghostex_gx_core::computer_icons::{computer_icon, system_logo};
    *SERVED_LOGO
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = logo
        .and_then(computer_icon)
        .map(|icon| icon.id)
        .or_else(|| system_logo(platform, None));
}

/// A host name without its domain: "studio.local" and "studio.example.com" are "studio".
#[cfg_attr(ghostex_web, allow(dead_code))]
fn short_host_name(host: &str) -> String {
    let host = host.trim();
    host.split('.')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(host)
        .to_string()
}

#[cfg(not(ghostex_web))]
fn read_name() -> String {
    chosen_name()
        .or_else(|| host_name().map(|host| short_host_name(&host)))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "Local".to_string())
}

/// The name given in the system, when there is one.
#[cfg(not(ghostex_web))]
fn chosen_name() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/usr/sbin/scutil")
            .args(["--get", "ComputerName"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        let name = String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        (!name.is_empty()).then_some(name)
    }
    #[cfg(target_os = "linux")]
    {
        let info = std::fs::read_to_string("/etc/machine-info").ok()?;
        info.lines().find_map(|line| {
            let value = line.trim().strip_prefix("PRETTY_HOSTNAME=")?;
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            (!value.is_empty()).then(|| value.to_string())
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// The host name (Windows: its DNS host name, else `COMPUTERNAME`).
#[cfg(not(ghostex_web))]
fn host_name() -> Option<String> {
    #[cfg(unix)]
    {
        let mut name = [0u8; 256];
        // SAFETY: the buffer is writable for its whole length and stays alive for the call.
        (unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } == 0).then(|| {
            let end = name
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(name.len());
            String::from_utf8_lossy(&name[..end]).trim().to_string()
        })
    }
    #[cfg(windows)]
    {
        windows_host_name().or_else(|| std::env::var("COMPUTERNAME").ok())
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Windows' host name as the user typed it (its DNS host name: their capitals and its full length,
/// which `COMPUTERNAME`'s 15 upper-case letters are not). gxserver and the app read it the same way
/// (server/src/remote_access/identity.rs, apps/desktop/src/host_name.rs).
#[cfg(all(windows, not(ghostex_web)))]
fn windows_host_name() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNamePhysicalDnsHostname, GetComputerNameExW,
    };
    let mut size: u32 = 0;
    // SAFETY: a null buffer with size 0 only asks for the needed size.
    unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize];
    // SAFETY: the buffer holds `size` UTF-16 units and stays alive for the call.
    if unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            buffer.as_mut_ptr(),
            &mut size,
        )
    } == 0
    {
        return None;
    }
    let name = String::from_utf16_lossy(&buffer[..size as usize])
        .trim()
        .to_string();
    (!name.is_empty()).then_some(name)
}
