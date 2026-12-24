//! The report a viewer copies when a screen could not be shown: what failed, this computer's
//! system, desktop and graphics card, and what to try, as plain text for a bug report or an agent.
//!
//! CDXC:RemoteScreen 2026-12-24 DECISION: "I want the people to have an error message they can
//! copy, so they can actually tell us that they had this issue, or they can send it to their agent
//! to modify their screen". Every way the screen helper can fail gives this one report. It goes
//! to strangers, so it names nobody: no computer, user or device names, no addresses, and paths
//! are masked. The viewer adds its own system at the end, since only it knows that.
//! SEE-ALSO: `ScreenProblem::report` in apps/desktop/src/app/window/remote_screen/window.rs and the
//! phone's src/remoteScreen/problemReport.ts (the viewer's lines).

use std::sync::OnceLock;

use super::diagnose::{Problem, CONNECT_LOG_FILE, NEEDS_ACCESSIBILITY, NEEDS_SCREEN_RECORDING};
use crate::{constants::GXSERVER_VERSION, session_chat_report::mask::ReportMask};

/// What stays the same while gxserver runs.
struct Facts {
    system: String,
    graphics: String,
}

fn facts() -> &'static Facts {
    static FACTS: OnceLock<Facts> = OnceLock::new();
    FACTS.get_or_init(|| Facts {
        system: format!("{}, {}", system(), std::env::consts::ARCH),
        graphics: graphics().unwrap_or_else(|| "unknown".to_string()),
    })
}

pub(super) fn text(problem: &Problem) -> String {
    let facts = facts();
    let mut out = format!(
        "Ghostex Remote screen report\n\nWhat failed: {}\n\nComputer whose screen was opened:\n- System: {}\n",
        without_names(&problem.title),
        facts.system,
    );
    #[cfg(target_os = "linux")]
    out.push_str(&format!("- Desktop: {}\n", super::gate::desktop_label()));
    out.push_str(&format!(
        "- Graphics card: {}\n- Ghostex: {GXSERVER_VERSION}\n- Screen helper: {}\n\nDetails:\n- Problem: {}\n",
        facts.graphics,
        if super::helper::helper_binary().is_some() {
            "installed"
        } else {
            "not installed"
        },
        problem.code,
    ));
    if let Some(format) = &problem.picture_format {
        out.push_str(&format!("- Picture format: {format}\n"));
    }
    if !problem.details.is_empty() {
        out.push_str(&format!(
            "- What the screen helper said: {}\n",
            private(&problem.details)
        ));
    }
    out.push_str("\nWhat to try:\n");
    if problem.tries.is_empty() {
        out.push_str(&format!("- {}\n", without_names(&problem.steps)));
    }
    for step in &problem.tries {
        out.push_str(&format!("- {step}\n"));
    }
    if matches!(problem.code, NEEDS_SCREEN_RECORDING | NEEDS_ACCESSIBILITY) {
        out.push_str(&missing_from_list_step());
    }
    out.push_str(&format!(
        "\nFor an agent on that computer: check the steps above, then read `ghostex logs --file remote-screen-helper.log`, `ghostex logs --file {CONNECT_LOG_FILE}` and `ghostex guide` for Remote screen. Do not approve system permission dialogs for the user; tell them which switch to turn on.\n"
    ));
    out
}

/// What to do when GhostexScreen is not in System Settings' Screen & System Audio Recording list.
///
/// Use the same standalone bundle that requests access and captures the screen (#1840).
fn missing_from_list_step() -> String {
    let bundle = super::helper::helper_binary()
        .and_then(|binary| {
            binary
                .ancestors()
                .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
                .map(|dir| dir.display().to_string())
        })
        .unwrap_or_else(|| {
            crate::ghostex_cli::rpc::ghostex_data_home()
                .join("remote-screen.noindex/GhostexScreen.app")
                .display()
                .to_string()
        });
    // macOS's Go to Folder takes `~`, which keeps the user's name out. A folder someone chose can
    // name them or their work too, so only the usual places are written out.
    let in_home = home()
        .filter(|_| std::env::var_os("GHOSTEX_HOME").is_none())
        .and_then(|home| Some(format!("~{}", bundle.strip_prefix(&home)?)));
    let place = match in_home {
        Some(path) => format!("paste {path}"),
        None if bundle.starts_with("/Applications/") => format!("paste {bundle}"),
        None => "open the folder that holds GhostexScreen.app".to_string(),
    };
    format!(
        "- If the switch is already on, select GhostexScreen, click the minus button and drag the new icon from the floating window into the list. To add it manually, click +, press Cmd+Shift+G and {place}.\n"
    )
}

fn home() -> Option<String> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|home| home.len() > 1)
}

/// The words of a title or its steps, where this computer's name reads as "that computer".
fn without_names(text: &str) -> String {
    let name = crate::connected_computers::this_computer_name();
    ReportMask::new([(name, "that computer")]).apply(text)
}

/// The helper's own lines without this computer's and its user's names, addresses, paths and ids.
fn private(text: &str) -> String {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default();
    let home_name = home()
        .and_then(|home| home.rsplit(['/', '\\']).next().map(str::to_string))
        .unwrap_or_default();
    let host = crate::remote_access::identity::host_name().unwrap_or_default();
    let mask = ReportMask::new([
        (
            crate::connected_computers::this_computer_name(),
            "<computer>",
        ),
        (
            crate::remote_access::identity::short_host_name(&host),
            "<computer>",
        ),
        (host, "<computer>"),
        (user, "<user>"),
        (home_name, "<user>"),
    ]);
    mask.apply(text)
        .split(' ')
        .map(|word| {
            let bare = word.trim_matches(|c: char| !c.is_ascii_hexdigit() && c != ':');
            let address = bare.parse::<std::net::IpAddr>().is_ok()
                || bare.parse::<std::net::SocketAddr>().is_ok()
                || word
                    .trim_matches(|c| matches!(c, '(' | ')' | ','))
                    .parse::<std::net::SocketAddr>()
                    .is_ok();
            if address {
                "<address>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(target_os = "linux")]
fn system() -> String {
    let name = ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|value| value.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "Linux".to_string());
    match read("/proc/sys/kernel/osrelease") {
        Some(kernel) => format!("{name} (Linux {kernel})"),
        None => name,
    }
}

#[cfg(target_os = "linux")]
fn read(path: impl AsRef<std::path::Path>) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// Every graphics card with its kernel driver: `NVIDIA GeForce RTX 4060 (nvidia 620.73.04)`.
#[cfg(target_os = "linux")]
fn graphics() -> Option<String> {
    let mut cards: Vec<_> = std::fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("card"))
                .is_some_and(|number| number.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|entry| entry.path().join("device"))
        .collect();
    cards.sort();
    let names: Vec<String> = cards
        .iter()
        .filter_map(|card| graphics_card(card))
        .collect();
    if names.is_empty() {
        return Some("none found".to_string());
    }
    Some(names.join("; "))
}

#[cfg(target_os = "linux")]
fn graphics_card(device: &std::path::Path) -> Option<String> {
    let uevent = read(device.join("uevent"))?;
    let field = |key: &str| {
        uevent
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::to_string)
    };
    let driver = field("DRIVER").unwrap_or_else(|| "no driver".to_string());
    let version = read(format!("/sys/module/{driver}/version"));
    let id = |name: &str| read(device.join(name)).map(|id| id.trim_start_matches("0x").to_string());
    // The NVIDIA driver names its card itself; for the rest the system's PCI list does.
    let nvidia = field("PCI_SLOT_NAME")
        .and_then(|slot| read(format!("/proc/driver/nvidia/gpus/{slot}/information")))
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("Model:"))
                .map(|model| model.trim().to_string())
        });
    let name = nvidia.or_else(|| {
        let (vendor, model) = (id("vendor")?, id("device")?);
        let known = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
            .iter()
            .find_map(|path| std::fs::read(path).ok())
            .and_then(|list| pci_name(&String::from_utf8_lossy(&list), &vendor, &model));
        Some(known.unwrap_or_else(|| format!("PCI {vendor}:{model}")))
    });
    let name = name.unwrap_or_else(|| "Unknown card".to_string());
    Some(match version {
        Some(version) => format!("{name} ({driver} {version})"),
        None => format!("{name} ({driver})"),
    })
}

/// A card's maker and model from the system's `pci.ids`.
#[cfg(target_os = "linux")]
fn pci_name(list: &str, vendor: &str, model: &str) -> Option<String> {
    let mut lines = list.lines();
    let maker = lines.find_map(|line| line.strip_prefix(vendor)?.strip_prefix("  "))?;
    let model = lines
        .take_while(|line| line.starts_with(['\t', '#']))
        .find_map(|line| {
            line.strip_prefix('\t')?
                .strip_prefix(model)?
                .strip_prefix("  ")
        });
    Some(match model {
        Some(model) => format!("{maker} {model}"),
        None => maker.to_string(),
    })
}

#[cfg(target_os = "macos")]
fn system() -> String {
    match super::gate::macos_product_version() {
        Some(version) => format!("macOS {version}"),
        None => "macOS".to_string(),
    }
}

/// An Apple chip names its graphics too; the driver is part of macOS.
#[cfg(target_os = "macos")]
fn graphics() -> Option<String> {
    // An Intel Mac's processor name says nothing about its graphics.
    if cfg!(not(target_arch = "aarch64")) {
        return None;
    }
    let output = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()?;
    let chip = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!chip.is_empty()).then(|| format!("{chip} (built in)"))
}

#[cfg(windows)]
fn registry_values(key: &str, name: &str, deep: bool) -> Vec<String> {
    let mut command = crate::platform::process::background_command("reg");
    command.args(["query", key, "/v", name]);
    if deep {
        command.arg("/s");
    }
    let Ok(output) = command.output() else {
        return Vec::new();
    };
    // `reg` ends with an error when one subkey is closed to it, after listing the others.
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().strip_prefix(name)?.split_once("REG_SZ"))
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

#[cfg(windows)]
fn system() -> String {
    let key = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let value = |name| registry_values(key, name, false).into_iter().next();
    let build = value("CurrentBuild").unwrap_or_default();
    // Windows 11 still says "Windows 10" in ProductName; build 22000 and later is Windows 11.
    let name = if build.parse::<u32>().is_ok_and(|build| build >= 22_000) {
        "Windows 11"
    } else {
        "Windows 10"
    };
    match value("DisplayVersion") {
        Some(version) => format!("{name} {version} (build {build})"),
        None => format!("{name} (build {build})"),
    }
}

#[cfg(windows)]
fn graphics() -> Option<String> {
    let class =
        r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let names = registry_values(class, "DriverDesc", true);
    let versions = registry_values(class, "DriverVersion", true);
    let cards: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(at, name)| match versions.get(at) {
            Some(version) if versions.len() == names.len() => format!("{name} (driver {version})"),
            _ => name.clone(),
        })
        .collect();
    (!cards.is_empty()).then(|| cards.join("; "))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn system() -> String {
    std::env::consts::OS.to_string()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn graphics() -> Option<String> {
    None
}
