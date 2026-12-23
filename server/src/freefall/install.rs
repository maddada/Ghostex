//! Installing Freefall in Ghostex's own folder (`<app data>/freefall/`): its source at the pinned
//! commit we reviewed (`src/`), its Python brain in `src/.venv`, and the program the desktop runs:
//! on a Mac Ghostex's Swift driver built against Freefall's own Swift package (`driver/`, source in
//! `driver/` next to this file), on Linux and Windows the fork's `freefall-linux` or
//! `freefall-windows.exe` downloaded from its release and checked against a pinned SHA-256 (`bin/`).
//! Nothing is installed system-wide, nothing runs as root or administrator, and no key is involved.
//!
//! CDXC:Freefall 2026-12-16 DECISION:
//! User (Q1662, "b-upstream"): "let's do linux wayland hyperland to begin with (this is what omarchy uses which is the most popular OS for agentic dev) ... i want this to be fork of freefall that we publish and use in ghostex". Linux installs the published fork (github.com/maddada/freefall, branch linux-hyprland): Freefall 0.2.0 plus wlr-screencopy capture, drive input through the wlr virtual pointer and keyboard, and `freefall-linux control`, which takes the same stdin commands as the Mac driver. The Mac keeps the upstream commit its Swift driver was written and tested against until that driver moves to 0.2.0.
//! User (Q1745, "windows-upstream"): Windows next, from the same fork caught up to upstream Freefall 0.2.0 (branch windows): upstream's Windows client plus the same control mode, WASAPI live voice and paced typing. The desktop says it runs on Windows (`client: "windows"`), so a gxserver running in WSL installs the Windows helper for it too, with the brain in WSL.
//!
//! CDXC:Freefall 2026-12-15 DECISION:
//! User (Q1655, "Ghostex installs it on first use"): the first time Freefall is turned on, Ghostex asks, then downloads a version we checked and builds it in its own folder, the way Install Hex works for Dictation. The commit is pinned and checked after the download; moving to a newer Freefall means reviewing it again and changing the pins below.
//! CDXC:Freefall 2026-12-15 WHY: Freefall's headless `freefall-client` streams the screen but never opens the microphone, and it takes no commands once started, so the desktop could not turn Live on and off or talk to it. The driver is ~300 lines of Swift that use Freefall's own FreefallClient library (capture, actions, overlay, microphone) and take their commands from the desktop on stdin, instead of a fork of Freefall.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::paths::GxserverPaths;
use crate::platform::process::NoConsoleWindow as _;

/// Which program drives the screen for the desktop asking: a Mac's Swift driver, the fork's
/// Linux client, or the fork's Windows client (also for a desktop on Windows whose gxserver runs
/// in WSL).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Client {
    Mac,
    Linux,
    Windows,
}

impl Client {
    /// This gxserver's own platform's client.
    pub(super) fn native() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Mac
        }
    }

    /// The client a request is for: the desktop sends `client: "windows"` on Windows, which a
    /// gxserver in WSL (a Linux build) needs to install and start the Windows helper. Older
    /// desktops send nothing and get this gxserver's own platform's client.
    pub(super) fn of_request(body: &Value) -> Self {
        let asked = crate::domain::read_domain_rpc_params(body)
            .ok()
            .and_then(|params| {
                params
                    .get("client")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        match asked.as_deref() {
            Some("windows") if windows_client_possible() => Self::Windows,
            _ => Self::native(),
        }
    }
}

/// A Windows desktop's helper can run next to this gxserver: it is the Windows build, or a Linux
/// build inside WSL on that Windows computer.
fn windows_client_possible() -> bool {
    cfg!(windows) || (cfg!(target_os = "linux") && crate::managed_tools::platform::is_wsl())
}

/// How the helper the desktop runs is installed.
enum Helper {
    /// Built from Ghostex's Swift source against the pinned Freefall (Mac).
    Swift,
    /// Downloaded from the fork's release and kept only when its SHA-256 is this one.
    Download {
        url: &'static str,
        sha256: &'static str,
        file_name: &'static str,
        /// The text `control --help` prints, which shows it can run here.
        usage: &'static str,
    },
}

/// The Freefall commit, its label in Settings, and the helper of one client.
struct Pin {
    repository: &'static str,
    commit: &'static str,
    label: &'static str,
    helper: Helper,
}

/// The pins (reviewed: MIT, pinned dependencies, no install hooks, network only to the model
/// providers the user picks). Mac: upstream 0.1.0, which its Swift driver was written against.
/// Linux: Ghostex's fork at the same base as Windows (upstream 0.2.0 at e369e3e plus the Hyprland
/// and sway client and the shared control mode, 2026-12-16).
/// Windows: the fork's windows branch (upstream 0.2.0 at e369e3e plus the control mode, WASAPI
/// voice and paced typing, 2026-12-16), its `freefall-windows.exe` built from that commit.
fn pin(client: Client) -> Pin {
    match client {
        Client::Mac => Pin {
            repository: "https://github.com/walidboulanouar/freefall",
            commit: "73a42ccf248f223d8be67164eee7735c5767de99",
            label: "0.1.0 (73a42cc)",
            helper: Helper::Swift,
        },
        Client::Linux => Pin {
            repository: "https://github.com/maddada/freefall",
            commit: "a4ac95a6692718dfee76ffb1e859d5910855db0e",
            label: "0.2.0 for Linux (a4ac95a)",
            helper: Helper::Download {
                url: "https://github.com/maddada/freefall/releases/download/ghostex-linux-a4ac95a/freefall-linux-x86_64",
                sha256: "57e71b97dc8831271192933e73000d1b5ef3c9440cbf8d210fc78661cb7d81b1",
                file_name: "freefall-linux",
                usage: "usage: freefall-linux control",
            },
        },
        Client::Windows => Pin {
            repository: "https://github.com/maddada/freefall",
            commit: "b9d6f1c470901d0a287d41aab783f4dec47b2fa3",
            label: "0.2.0 for Windows (b9d6f1c)",
            helper: Helper::Download {
                url: "https://github.com/maddada/freefall/releases/download/ghostex-windows-b9d6f1c/freefall-windows-x86_64.exe",
                sha256: "4a0bf4aef5da16a30f1a49f85944fbba57f3b4ee2377be7d55092533141035e5",
                file_name: "freefall-windows.exe",
                usage: "usage: freefall-windows control",
            },
        },
    }
}

const DRIVER_PACKAGE: &str = include_str!("driver/Package.swift");
const DRIVER_MAIN: &str = include_str!("driver/main.swift");
/// The driver's name in `driver/.build/release/`.
const DRIVER_PRODUCT: &str = "ghostex-freefall";

/// A stuck step is stopped after this.
const STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How many of a failed step's last lines Settings shows.
const FAILURE_LINES: usize = 6;

/// Freefall's folder.
pub(super) fn root(paths: &GxserverPaths) -> PathBuf {
    paths.app_data_dir.join("freefall")
}

fn source_dir(paths: &GxserverPaths) -> PathBuf {
    root(paths).join("src")
}

fn driver_dir(paths: &GxserverPaths) -> PathBuf {
    root(paths).join("driver")
}

fn record_path(paths: &GxserverPaths) -> PathBuf {
    root(paths).join("installed.json")
}

/// The brain's Python, inside Freefall's own virtual environment (where this gxserver runs).
pub(super) fn brain_python(paths: &GxserverPaths) -> PathBuf {
    let venv = source_dir(paths).join(".venv");
    if cfg!(windows) {
        venv.join("Scripts").join("python.exe")
    } else {
        venv.join("bin").join("python")
    }
}

pub(super) fn brain_cwd(paths: &GxserverPaths) -> PathBuf {
    source_dir(paths)
}

/// The program the desktop runs: the Mac's Swift driver, or the fork's `freefall-linux` /
/// `freefall-windows.exe`, which the desktop runs as `<it> control`. A path where this gxserver
/// runs; a Windows desktop with gxserver in WSL turns it into a Windows path.
pub(super) fn driver_path(paths: &GxserverPaths, client: Client) -> PathBuf {
    match pin(client).helper {
        Helper::Swift => driver_dir(paths)
            .join(".build")
            .join("release")
            .join(DRIVER_PRODUCT),
        Helper::Download { file_name, .. } => root(paths).join("bin").join(file_name),
    }
}

/// Which helper this gxserver installs, so an update of Ghostex that changes it installs it
/// again: the pinned SHA-256 of a downloaded helper, or a fingerprint of the Swift driver's source.
fn driver_fingerprint(client: Client) -> String {
    match pin(client).helper {
        Helper::Download { sha256, .. } => sha256[..16].to_string(),
        Helper::Swift => {
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(DRIVER_PACKAGE.as_bytes());
            hasher.update(DRIVER_MAIN.as_bytes());
            hex::encode(&hasher.finalize()[..8])
        }
    }
}

/// Whether the pinned commit and this gxserver's helper for `client` are installed and their
/// files are there.
pub(super) fn installed(paths: &GxserverPaths, client: Client) -> bool {
    let Ok(text) = std::fs::read_to_string(record_path(paths)) else {
        return false;
    };
    let Ok(record) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    record.get("commit").and_then(Value::as_str) == Some(pin(client).commit)
        && record.get("driver").and_then(Value::as_str) == Some(driver_fingerprint(client).as_str())
        && brain_python(paths).is_file()
        && driver_path(paths, client).is_file()
}

/// Where an install stands, for Settings and the panel.
#[derive(Clone, Default)]
pub(super) enum Phase {
    #[default]
    Idle,
    Running {
        step: &'static str,
    },
    Failed {
        message: String,
        lines: Vec<String>,
    },
}

fn phase_cell() -> &'static Arc<Mutex<Phase>> {
    static PHASE: OnceLock<Arc<Mutex<Phase>>> = OnceLock::new();
    PHASE.get_or_init(Default::default)
}

fn set_phase(phase: Phase) {
    if let Ok(mut cell) = phase_cell().lock() {
        *cell = phase;
    }
}

pub(super) fn phase() -> Phase {
    phase_cell()
        .lock()
        .map(|phase| phase.clone())
        .unwrap_or_default()
}

/// `install` in `/api/readFreefall`.
pub(super) fn client_view(paths: &GxserverPaths, client: Client) -> Value {
    let state = match phase() {
        Phase::Running { step } => json!({"state": "installing", "step": step}),
        Phase::Failed { message, lines } => {
            json!({"state": "failed", "message": message, "lines": lines})
        }
        Phase::Idle if installed(paths, client) => json!({"state": "installed"}),
        Phase::Idle => json!({"state": "missing"}),
    };
    let pin = pin(client);
    let mut view = state;
    if let Value::Object(fields) = &mut view {
        fields.insert("version".to_string(), json!(pin.label));
        fields.insert("repository".to_string(), json!(pin.repository));
    }
    view
}

/// Starts an install in the background unless one is running. Answers at once; Settings and the
/// panel follow it through `/api/readFreefall`.
pub(super) fn start(paths: &GxserverPaths, client: Client) -> Result<(), String> {
    if !super::feature::platform_supported() {
        return Err(super::feature::unsupported_message().to_string());
    }
    {
        let mut cell = phase_cell()
            .lock()
            .map_err(|_| "Couldn't start the install.".to_string())?;
        if matches!(*cell, Phase::Running { .. }) {
            return Ok(());
        }
        *cell = Phase::Running {
            step: "Getting ready",
        };
    }
    let paths = paths.clone();
    std::thread::Builder::new()
        .name("freefall-install".to_string())
        .spawn(move || {
            let outcome = run(&paths, client);
            set_phase(match outcome {
                Ok(()) => Phase::Idle,
                Err(failure) => Phase::Failed {
                    message: failure.message,
                    lines: failure.lines,
                },
            });
        })
        .map(|_| ())
        .map_err(|error| format!("Couldn't start the install: {error}"))
}

struct Failure {
    message: String,
    lines: Vec<String>,
}

impl Failure {
    fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            lines: Vec::new(),
        }
    }
}

/// The folders the install's tools are looked up in. A gxserver started by launchd has almost no
/// PATH, and Homebrew, uv and the Command Line Tools live in these folders. On Windows it is the
/// PATH a program started now gets (so git or uv installed with winget while gxserver runs is
/// found on Retry); uv's own installer, mise and winget put their programs in the rest.
fn tool_dirs(paths: &GxserverPaths) -> Vec<PathBuf> {
    let home = &paths.home_dir;
    if cfg!(windows) {
        let mut dirs = crate::platform::live_path::directories();
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("mise").join("shims"));
            dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
        }
        return dirs;
    }
    vec![
        home.join(".local/bin"),
        home.join(".cargo/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/usr/sbin"),
        PathBuf::from("/sbin"),
    ]
}

/// The PATH the install's tools run with.
fn tool_path(paths: &GxserverPaths) -> std::ffi::OsString {
    std::env::join_paths(tool_dirs(paths)).unwrap_or_default()
}

/// A program by name in the tool folders (`uv` is `uv.exe`, or a `.cmd` shim, on Windows).
fn find_tool(paths: &GxserverPaths, names: &[&str]) -> Option<PathBuf> {
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    for folder in tool_dirs(paths) {
        for name in names {
            for suffix in suffixes {
                let candidate = folder.join(format!("{name}{suffix}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Runs one step, keeping its output's last lines for a failure.
fn step(
    paths: &GxserverPaths,
    label: &'static str,
    program: &Path,
    args: &[&str],
    cwd: &Path,
) -> Result<String, Failure> {
    set_phase(Phase::Running { step: label });
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .env("PATH", tool_path(paths))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .no_console_window();
    if !cfg!(windows) {
        command.env("HOME", &paths.home_dir);
    }
    let mut child = command.spawn().map_err(|error| {
        Failure::plain(format!(
            "{label}: couldn't run {}: {error}",
            program.display()
        ))
    })?;
    let output = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut readers = Vec::new();
    for stream in [
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let output = output.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Ok(mut lines) = output.lock() {
                    lines.push(line);
                    let excess = lines.len().saturating_sub(200);
                    lines.drain(..excess);
                }
            }
        }));
    }
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > STEP_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::plain(format!(
                    "{label} took too long and was stopped."
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(error) => return Err(Failure::plain(format!("{label}: {error}"))),
        }
    };
    for reader in readers {
        let _ = reader.join();
    }
    let lines = output.lock().map(|lines| lines.clone()).unwrap_or_default();
    if status.success() {
        return Ok(lines.join("\n"));
    }
    let kept: Vec<String> = lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let tail = kept[kept.len().saturating_sub(FAILURE_LINES)..].to_vec();
    Err(Failure {
        message: format!("{label} failed."),
        lines: tail,
    })
}

/// A Python 3.11 or newer, for a computer without uv.
fn find_python(paths: &GxserverPaths) -> Option<PathBuf> {
    let candidates: &[&str] = if cfg!(windows) {
        &["python.exe", "python3.exe"]
    } else {
        &["python3.13", "python3.12", "python3.11", "python3"]
    };
    for folder in tool_dirs(paths) {
        for name in candidates {
            let candidate = folder.join(name);
            if !candidate.is_file() {
                continue;
            }
            let ok = Command::new(&candidate)
                .args([
                    "-c",
                    "import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .no_console_window()
                .status()
                .is_ok_and(|status| status.success());
            if ok {
                return Some(candidate);
            }
        }
    }
    None
}

/// The git the install runs: Apple's (checked for first, below) on a Mac, the one on PATH on
/// Linux and Windows.
fn git_program(paths: &GxserverPaths) -> Result<PathBuf, Failure> {
    if cfg!(target_os = "macos") {
        return Ok(PathBuf::from("/usr/bin/git"));
    }
    find_tool(paths, &["git"]).ok_or_else(|| {
        Failure::plain(if cfg!(windows) {
            "Freefall needs git. Install Git for Windows (winget install Git.Git), then try again."
        } else {
            "Freefall needs git. Install it (sudo pacman -S git on Arch), then try again."
        })
    })
}

/// What the client needs on this computer besides Python and git.
fn check_platform_tools(paths: &GxserverPaths, client: Client) -> Result<(), Failure> {
    match client {
        // Windows' microphone and speaker are built in (WASAPI).
        Client::Windows => Ok(()),
        Client::Linux => {
            if find_tool(paths, &["pw-record"]).is_none() {
                return Err(Failure::plain(
                    "Freefall needs PipeWire's pw-record and pw-play for the microphone and its voice. Install pipewire (sudo pacman -S pipewire on Arch), then try again.",
                ));
            }
            Ok(())
        }
        Client::Mac => {
            // Apple's Command Line Tools bring git and Swift. Without them /usr/bin/git opens
            // Apple's installer dialog, so check first and say what to run.
            let clt = Command::new("/usr/bin/xcode-select")
                .arg("-p")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if !clt {
                return Err(Failure::plain(
                    "Freefall needs Apple's Command Line Tools. Run xcode-select --install in Terminal, then try again.",
                ));
            }
            Ok(())
        }
    }
}

/// What to install for Python, said for this computer.
fn python_missing_message() -> &'static str {
    if cfg!(windows) {
        "Freefall needs Python 3.11 or newer, or uv. Install uv (winget install astral-sh.uv) or Python (winget install Python.Python.3.12), then try again."
    } else if cfg!(target_os = "linux") {
        "Freefall needs Python 3.11 or newer, or uv. Install uv (sudo pacman -S uv on Arch) or Python, then try again."
    } else {
        "Freefall needs Python 3.11 or newer, or uv. Install uv (brew install uv) or Python (brew install python), then try again."
    }
}

fn run(paths: &GxserverPaths, client: Client) -> Result<(), Failure> {
    let pin = pin(client);
    check_platform_tools(paths, client)?;
    let uv = find_tool(paths, &["uv"]);
    let python = if uv.is_some() {
        None
    } else {
        find_python(paths)
    };
    if uv.is_none() && python.is_none() {
        return Err(Failure::plain(python_missing_message()));
    }
    let root = root(paths);
    let source = source_dir(paths);
    std::fs::create_dir_all(&root)
        .map_err(|error| Failure::plain(format!("Couldn't create Freefall's folder: {error}")))?;
    let _ = std::fs::remove_file(record_path(paths));

    // The source, at the pinned commit only.
    let git = git_program(paths)?;
    let git = git.as_path();
    if !source.join(".git").is_dir() {
        let _ = std::fs::remove_dir_all(&source);
        std::fs::create_dir_all(&source).map_err(|error| {
            Failure::plain(format!("Couldn't create Freefall's folder: {error}"))
        })?;
        step(
            paths,
            "Downloading Freefall",
            git,
            &["init", "--quiet"],
            &source,
        )?;
    }
    step(
        paths,
        "Downloading Freefall",
        git,
        &[
            "fetch",
            "--quiet",
            "--depth",
            "1",
            pin.repository,
            pin.commit,
        ],
        &source,
    )?;
    step(
        paths,
        "Downloading Freefall",
        git,
        &["checkout", "--quiet", "--force", "--detach", "FETCH_HEAD"],
        &source,
    )?;
    let head = step(
        paths,
        "Checking the download",
        git,
        &["rev-parse", "HEAD"],
        &source,
    )?;
    if head.trim() != pin.commit {
        return Err(Failure::plain(
            "The downloaded Freefall isn't the version Ghostex checked, so it wasn't installed.",
        ));
    }

    // The brain: Freefall's pinned dependencies in its own virtual environment.
    let venv = source.join(".venv");
    let venv_text = venv.display().to_string();
    let source_text = source.display().to_string();
    let venv_python = brain_python(paths);
    let venv_python_text = venv_python.display().to_string();
    if let Some(uv) = &uv {
        if !venv_python.is_file() {
            step(
                paths,
                "Installing Freefall's Python",
                uv,
                &["venv", "--quiet", "--python", ">=3.11", &venv_text],
                &source,
            )?;
        }
        step(
            paths,
            "Installing Freefall",
            uv,
            &[
                "pip",
                "install",
                "--quiet",
                "--python",
                &venv_python_text,
                "-e",
                &source_text,
            ],
            &source,
        )?;
    } else if let Some(python) = &python {
        if !venv_python.is_file() {
            step(
                paths,
                "Installing Freefall's Python",
                python,
                &["-m", "venv", &venv_text],
                &source,
            )?;
        }
        step(
            paths,
            "Installing Freefall",
            &venv_python,
            &["-m", "pip", "install", "--quiet", "-e", &source_text],
            &source,
        )?;
    }
    step(
        paths,
        "Checking Freefall",
        &venv_python,
        &["-m", "freefall.cli", "--version"],
        &source,
    )?;

    install_driver(paths, client)?;

    let record = json!({
        "commit": pin.commit,
        "driver": driver_fingerprint(client),
        "client": format!("{client:?}").to_lowercase(),
        "installedAt": chrono::Utc::now().to_rfc3339(),
    });
    std::fs::write(record_path(paths), record.to_string())
        .map_err(|error| Failure::plain(format!("Couldn't finish the install: {error}")))
}

fn install_driver(paths: &GxserverPaths, client: Client) -> Result<(), Failure> {
    match pin(client).helper {
        Helper::Swift => build_swift_driver(paths),
        Helper::Download {
            url,
            sha256,
            file_name,
            usage,
        } => download_helper(paths, client, url, sha256, file_name, usage),
    }
}

/// Linux and Windows: the fork's client, downloaded from its release and kept only when its
/// SHA-256 is the pinned one.
fn download_helper(
    paths: &GxserverPaths,
    client: Client,
    url: &str,
    sha256: &str,
    file_name: &str,
    usage: &str,
) -> Result<(), Failure> {
    use sha2::{Digest, Sha256};
    const MAX_BYTES: u64 = 64 * 1024 * 1024;
    set_phase(Phase::Running {
        step: "Downloading Freefall's helper",
    });
    let agent: ureq::Agent = crate::http_agent::config()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .max_redirects(8)
        .user_agent("Ghostex")
        .build()
        .into();
    let bytes = agent
        .get(url)
        .call()
        .map_err(|error| {
            Failure::plain(format!(
                "Couldn't download Freefall's helper. Check the internet connection and try again. ({error})"
            ))
        })?
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .map_err(|error| Failure::plain(format!("Couldn't download Freefall's helper: {error}")))?;
    if hex::encode(Sha256::digest(&bytes)) != sha256 {
        return Err(Failure::plain(
            "The downloaded helper isn't the one Ghostex checked, so it wasn't installed.",
        ));
    }
    let target = driver_path(paths, client);
    let folder = target.parent().unwrap_or(Path::new("."));
    let partial = folder.join(format!("{file_name}.partial"));
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(&partial, &bytes))
        .and_then(|()| make_executable(&partial))
        .and_then(|()| std::fs::rename(&partial, &target))
        .map_err(|error| Failure::plain(format!("Couldn't save Freefall's helper: {error}")))?;
    // A gxserver in WSL saved the Windows helper for the desktop, which runs it on Windows.
    if client == Client::Windows && !cfg!(windows) {
        return Ok(());
    }
    step(
        paths,
        "Checking Freefall's helper",
        &target,
        &["control", "--help"],
        folder,
    )
    .or_else(|failure| {
        // `--help` prints the usage and exits 2; anything else means it can't run here.
        if failure.lines.iter().any(|line| line.contains(usage)) {
            Ok(String::new())
        } else {
            Err(failure)
        }
    })?;
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Mac: the driver, built against Freefall's Swift package.
fn build_swift_driver(paths: &GxserverPaths) -> Result<(), Failure> {
    let driver = driver_dir(paths);
    let sources = driver.join("Sources").join(DRIVER_PRODUCT);
    std::fs::create_dir_all(&sources)
        .map_err(|error| Failure::plain(format!("Couldn't create the driver's folder: {error}")))?;
    std::fs::write(driver.join("Package.swift"), DRIVER_PACKAGE)
        .and_then(|()| std::fs::write(sources.join("main.swift"), DRIVER_MAIN))
        .map_err(|error| Failure::plain(format!("Couldn't write the driver: {error}")))?;
    let swift = Path::new("/usr/bin/swift");
    let driver_text = driver.display().to_string();
    step(
        paths,
        "Building Freefall's helper",
        swift,
        &[
            "build",
            "--configuration",
            "release",
            "--package-path",
            &driver_text,
        ],
        &driver,
    )?;
    if !driver_path(paths, Client::Mac).is_file() {
        return Err(Failure::plain(
            "The helper built, but its program is missing.",
        ));
    }
    Ok(())
}
