//! Machine-wide development server discovery for the native Dev servers dropdown.
use crate::app::helpers::dev_server_stop::*;
use crate::app::helpers::remote::browser_sites::*;
use crate::app::helpers::remote::ports::*;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::app::helpers::titlebar::resource_monitor::*;
use crate::prelude::*;
#[cfg(target_os = "windows")]
use crate::windows_terminal_backend;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

struct DevListener {
    pid: u32,
    port: u16,
    command: String,
}

/// CDXC:Browser 2026-09-06 DECISION:
/// User: detect running services using Blink's method (https://github.com/megootronic/Blink), across the local computer rather than only the active project.
/// Enumerate TCP listeners, identify development runtimes, and inspect process arguments and working directories for framework/project metadata.
/// Keep each distinct port because this menu opens individual localhost locations, including multiple services hosted by one process.
pub(crate) fn discover_local_dev_servers(
    canceled: Arc<AtomicBool>,
    progress: futures::channel::mpsc::UnboundedSender<RemoteBrowserSite>,
) -> Result<Vec<RemoteBrowserSite>, String> {
    let listeners = local_dev_listeners()?;
    let pids = listeners
        .iter()
        .map(|listener| listener.pid)
        .collect::<Vec<_>>();
    #[cfg(not(target_os = "linux"))]
    let cwds = gpui_read_native_resource_process_cwds(&pids);
    #[cfg(target_os = "linux")]
    let cwds = pids
        .iter()
        .filter_map(|pid| {
            fs::read_link(format!("/proc/{pid}/cwd"))
                .ok()
                .map(|cwd| (*pid, cwd))
        })
        .collect::<HashMap<_, _>>();
    let table = ProcessTable::read();
    let servers = local_dev_server_processes(&table, &pids, &cwds);
    let mut sites = Vec::new();
    for batch in listeners.chunks(6) {
        if canceled.load(Ordering::Relaxed) {
            break;
        }
        let mut results = std::thread::scope(|scope| {
            let jobs = batch
                .iter()
                .map(|listener| {
                    let canceled = &canceled;
                    let progress = &progress;
                    let cwd = cwds.get(&listener.pid);
                    let args = table.command(listener.pid);
                    let server = servers.get(&listener.pid).cloned();
                    scope.spawn(move || {
                        let framework = dev_server_framework(args).unwrap_or(&listener.command);
                        let project = cwd.and_then(|path| dev_server_project_name(path));
                        let process = match project {
                            Some(project) => format!("{project} · {framework}"),
                            None => framework.to_string(),
                        };
                        let port = GpuiRemoteListeningPort {
                            address: "localhost".into(),
                            port: listener.port,
                            process: Some(process),
                            remotely_reachable: false,
                        };
                        let mut site = probe_browser_site(&port, None, canceled);
                        site.local_server = server;
                        let _ = progress.unbounded_send(site.clone());
                        site
                    })
                })
                .collect::<Vec<_>>();
            jobs.into_iter()
                .filter_map(|job| job.join().ok())
                .collect::<Vec<_>>()
        });
        sites.append(&mut results);
    }
    sites.sort_by_key(|site| site.port);
    Ok(sites)
}

/// The development servers of this computer, one for each port.
fn local_dev_listeners() -> Result<Vec<DevListener>, String> {
    let mut ports = std::collections::BTreeMap::new();
    for listener in local_listeners()? {
        if is_dev_server_command(&listener.command) {
            ports.entry(listener.port).or_insert(listener);
        }
    }
    Ok(ports.into_values().collect())
}

/// Every process that has `port` now.
pub(crate) fn port_holders(port: u16) -> Result<Vec<u32>, String> {
    let listeners = local_listeners()?.into_iter();
    Ok(pids_on(port, listeners))
}

/// Those of them that the list shows.
pub(crate) fn dev_server_holders(port: u16) -> Result<Vec<u32>, String> {
    let listeners = local_listeners()?.into_iter();
    Ok(pids_on(
        port,
        listeners.filter(|listener| is_dev_server_command(&listener.command)),
    ))
}

fn pids_on(port: u16, listeners: impl Iterator<Item = DevListener>) -> Vec<u32> {
    let mut pids = listeners
        .filter(|listener| listener.port == port)
        .map(|listener| listener.pid)
        .collect::<Vec<_>>();
    pids.sort_unstable();
    pids.dedup();
    pids
}

#[cfg(not(target_os = "windows"))]
fn local_listeners() -> Result<Vec<DevListener>, String> {
    #[cfg(target_os = "macos")]
    let executable = "/usr/sbin/lsof";
    #[cfg(not(target_os = "macos"))]
    let executable = "lsof";
    let output = Command::new(executable)
        .args(["-iTCP", "-sTCP:LISTEN", "-n", "-P", "-F", "pcn"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not list local services with lsof: {error}"))?;
    // lsof returns 1 when there are no matching sockets. A diagnostic instead of records is a failed scan.
    if !output.status.success() && output.stdout.is_empty() && !output.stderr.is_empty() {
        return Err("Could not inspect local listening ports with lsof.".into());
    }
    let mut pid = None;
    let mut command = String::new();
    let mut listeners = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value.parse::<u32>().ok();
            command.clear();
        } else if let Some(value) = line.strip_prefix('c') {
            command = value.to_string();
        } else if let Some(value) = line.strip_prefix('n') {
            let Some(pid) = pid else { continue };
            let Some((_, port)) = value.rsplit_once(':') else {
                continue;
            };
            let Ok(port) = port.parse::<u16>() else {
                continue;
            };
            listeners.push(DevListener {
                pid,
                port,
                command: command.clone(),
            });
        }
    }
    #[cfg(target_os = "linux")]
    for listener in &mut listeners {
        if let Some(program) = program_behind_thread_name(listener.pid, &listener.command) {
            listener.command = program;
        }
    }
    Ok(listeners)
}

/// CDXC:Browser 2027-01-01 WHY:
/// On Linux lsof gives the name of a process's first thread, and newer Node versions name theirs (`node-MainThread`, seen with 26.13), so their servers were missing from the list. The program's own file says what it is.
#[cfg(target_os = "linux")]
fn program_behind_thread_name(pid: u32, name: &str) -> Option<String> {
    if !name.ends_with("MainThread") {
        return None;
    }
    let program = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(program.file_name()?.to_string_lossy().into_owned())
}

/// CDXC:Browser 2026-10-05 WHY:
/// Native PowerShell mode runs agents and their dev servers as Win32 processes and has no WSL distribution to ask, so Windows listeners always come from the system TCP table; the WSL scan is added only when the WSL environment is selected.
#[cfg(target_os = "windows")]
fn local_listeners() -> Result<Vec<DevListener>, String> {
    let mut found = Vec::new();
    if windows_terminal_backend::current_preference()
        == windows_terminal_backend::WindowsTerminalBackendPreference::Wsl
    {
        found = local_wsl_listeners()?;
    }
    let listeners = gpui_read_windows_resource_servers()?;
    let names = gpui_read_windows_process_names(
        &listeners
            .iter()
            .map(|listener| listener.pid)
            .collect::<Vec<_>>(),
    );
    found.extend(listeners.into_iter().filter_map(|listener| {
        Some(DevListener {
            pid: listener.pid,
            port: listener.port,
            command: names.get(&listener.pid)?.clone(),
        })
    }));
    Ok(found)
}

#[cfg(target_os = "windows")]
fn local_wsl_listeners() -> Result<Vec<DevListener>, String> {
    let output = windows_terminal_backend::resource_server_snapshot()
        .ok_or_else(|| "Could not inspect local WSL listening ports.".to_string())?;
    let processes = gpui_read_native_resource_processes();
    let listeners = gpui_parse_native_resource_servers(&output).into_iter();
    Ok(listeners
        .filter_map(|listener| {
            let process = processes
                .iter()
                .find(|process| process.pid == listener.pid)?;
            let program = process.command.split_whitespace().next()?;
            Some(DevListener {
                pid: listener.pid,
                port: listener.port,
                command: program.rsplit('/').next()?.into(),
            })
        })
        .collect())
}

fn is_dev_server_command(command: &str) -> bool {
    matches!(
        command.to_ascii_lowercase().as_str(),
        "node"
            | "python"
            | "python3"
            | "ruby"
            | "cargo"
            | "go"
            | "php"
            | "java"
            | "deno"
            | "bun"
            | "tsx"
            | "npx"
            | "next-serv"
            | "next-server"
            | "uvicorn"
            | "gunicorn"
            | "puma"
    )
}

fn dev_server_framework(arguments: &str) -> Option<&'static str> {
    let args = arguments.to_ascii_lowercase();
    [
        ("Next.js", &["next"][..]),
        ("Vite", &["vite", "vitest"][..]),
        ("Nuxt", &["nuxt"][..]),
        ("Remix", &["remix"][..]),
        ("Astro", &["astro"][..]),
        ("Webpack", &["webpack"][..]),
        ("Django", &["manage.py", "django"][..]),
        ("Flask", &["flask"][..]),
        ("Rails", &["rails", "puma", "unicorn"][..]),
        ("Cargo", &["cargo"][..]),
        ("Go", &["go run", "go build"][..]),
        ("PHP", &["php", "artisan"][..]),
    ]
    .into_iter()
    .find(|(_, patterns)| patterns.iter().any(|pattern| args.contains(pattern)))
    .map(|(name, _)| name)
}

fn dev_server_project_name(directory: &Path) -> Option<String> {
    if let Ok(file) = fs::File::open(directory.join("package.json")) {
        use std::io::Read as _;
        if let Ok(value) = serde_json::from_reader::<_, serde_json::Value>(file.take(64 * 1024))
            && let Some(name) = value
                .get("name")
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.trim().is_empty())
        {
            return Some(name.to_string());
        }
    }
    if let Ok(file) = fs::File::open(directory.join("Cargo.toml")) {
        use std::io::Read as _;
        let mut manifest = String::new();
        let _ = file.take(64 * 1024).read_to_string(&mut manifest);
        let mut package = false;
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                package = line == "[package]";
            }
            if package
                && let Some(("name", value)) = line
                    .split_once('=')
                    .map(|(key, value)| (key.trim(), value.trim()))
                && let Some(name) = value
                    .strip_prefix('"')
                    .and_then(|value| value.split('"').next())
                    .filter(|name| !name.is_empty())
            {
                return Some(name.into());
            }
        }
    }
    directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}
