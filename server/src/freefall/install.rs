//! Installing Freefall in Ghostex's own folder (`<app data>/freefall/`): its source at the pinned
//! commit we reviewed (`src/`), its Python brain in `src/.venv`, and the program the desktop runs:
//! on a Mac Ghostex's Swift driver built against Freefall's own Swift package (`driver/`, source in
//! `driver/` next to this file), on Linux the fork's `freefall-linux` downloaded from its release
//! and checked against a pinned SHA-256 (`bin/`). Nothing is installed system-wide, nothing runs as
//! root, and no key is involved.
//!
//! CDXC:Freefall 2026-12-16 DECISION:
//! User (Q1662, "b-upstream"): "let's do linux wayland hyperland to begin with (this is what omarchy uses which is the most popular OS for agentic dev) ... i want this to be fork of freefall that we publish and use in ghostex". Linux installs the published fork (github.com/maddada/freefall, branch linux-hyprland): Freefall 0.2.0 plus wlr-screencopy capture, drive input through the wlr virtual pointer and keyboard, and `freefall-linux control`, which takes the same stdin commands as the Mac driver. The Mac keeps the upstream commit its Swift driver was written and tested against until that driver moves to 0.2.0.
//!
//! CDXC:Freefall 2026-12-15 DECISION:
//! User (Q1655, "Ghostex installs it on first use"): the first time Freefall is turned on, Ghostex asks, then downloads a version we checked and builds it in its own folder, the way Install Hex works for Dictation. The commit is pinned and checked after the download; moving to a newer Freefall means reviewing it again and changing `PINNED_COMMIT`.
//! CDXC:Freefall 2026-12-15 WHY: Freefall's headless `freefall-client` streams the screen but never opens the microphone, and it takes no commands once started, so the desktop could not turn Live on and off or talk to it. The driver is ~300 lines of Swift that use Freefall's own FreefallClient library (capture, actions, overlay, microphone) and take their commands from the desktop on stdin, instead of a fork of Freefall.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::paths::GxserverPaths;

/// The Freefall repository and the commit Ghostex installs (reviewed 2026-12-15: MIT, pinned
/// dependencies, no install hooks, network only to the model providers the user picks).
#[cfg(not(target_os = "linux"))]
pub(super) const REPOSITORY: &str = "https://github.com/walidboulanouar/freefall";
#[cfg(not(target_os = "linux"))]
pub(super) const PINNED_COMMIT: &str = "73a42ccf248f223d8be67164eee7735c5767de99";
/// What Settings calls this version.
#[cfg(not(target_os = "linux"))]
pub(super) const VERSION_LABEL: &str = "0.1.0 (73a42cc)";

/// Linux: Ghostex's fork (upstream 0.2.0 plus the Hyprland and sway client, reviewed 2026-12-16).
#[cfg(target_os = "linux")]
pub(super) const REPOSITORY: &str = "https://github.com/maddada/freefall";
#[cfg(target_os = "linux")]
pub(super) const PINNED_COMMIT: &str = "2dc2c811022d58f9a8530c3f122ba46d33f9a73f";
#[cfg(target_os = "linux")]
pub(super) const VERSION_LABEL: &str = "0.2.0 for Linux (2dc2c81)";
/// The fork's static x86_64 `freefall-linux` built from `PINNED_COMMIT`, and its SHA-256.
#[cfg(target_os = "linux")]
const LINUX_CLIENT_URL: &str = "https://github.com/maddada/freefall/releases/download/ghostex-linux-2dc2c81/freefall-linux-x86_64";
#[cfg(target_os = "linux")]
const LINUX_CLIENT_SHA256: &str =
    "4d390ca77ad533d09b12c37cece876a7b57b801278583140a54a2e4b531b43f6";

#[cfg(not(target_os = "linux"))]
const DRIVER_PACKAGE: &str = include_str!("driver/Package.swift");
#[cfg(not(target_os = "linux"))]
const DRIVER_MAIN: &str = include_str!("driver/main.swift");
#[cfg(not(target_os = "linux"))]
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

#[cfg(not(target_os = "linux"))]
fn driver_dir(paths: &GxserverPaths) -> PathBuf {
    root(paths).join("driver")
}

fn record_path(paths: &GxserverPaths) -> PathBuf {
    root(paths).join("installed.json")
}

/// The brain's Python, inside Freefall's own virtual environment.
pub(super) fn brain_python(paths: &GxserverPaths) -> PathBuf {
    source_dir(paths).join(".venv").join("bin").join("python")
}

pub(super) fn brain_cwd(paths: &GxserverPaths) -> PathBuf {
    source_dir(paths)
}

/// The driver binary the desktop runs.
#[cfg(not(target_os = "linux"))]
pub(super) fn driver_path(paths: &GxserverPaths) -> PathBuf {
    driver_dir(paths)
        .join(".build")
        .join("release")
        .join(DRIVER_PRODUCT)
}

/// The fork's `freefall-linux`, which the desktop runs as `freefall-linux control`.
#[cfg(target_os = "linux")]
pub(super) fn driver_path(paths: &GxserverPaths) -> PathBuf {
    root(paths).join("bin").join("freefall-linux")
}

/// Which helper this gxserver installs, so an update of Ghostex that changes it installs it again.
#[cfg(target_os = "linux")]
fn driver_fingerprint() -> String {
    LINUX_CLIENT_SHA256[..16].to_string()
}

/// A fingerprint of the driver source this gxserver carries, so an update of Ghostex that
/// changes it builds the driver again.
#[cfg(not(target_os = "linux"))]
fn driver_fingerprint() -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(DRIVER_PACKAGE.as_bytes());
    hasher.update(DRIVER_MAIN.as_bytes());
    hex::encode(&hasher.finalize()[..8])
}

/// Whether the pinned commit and this gxserver's driver are installed and their files are there.
pub(super) fn installed(paths: &GxserverPaths) -> bool {
    let Ok(text) = std::fs::read_to_string(record_path(paths)) else {
        return false;
    };
    let Ok(record) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    record.get("commit").and_then(Value::as_str) == Some(PINNED_COMMIT)
        && record.get("driver").and_then(Value::as_str) == Some(driver_fingerprint().as_str())
        && brain_python(paths).is_file()
        && driver_path(paths).is_file()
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
pub(super) fn client_view(paths: &GxserverPaths) -> Value {
    let state = match phase() {
        Phase::Running { step } => json!({"state": "installing", "step": step}),
        Phase::Failed { message, lines } => {
            json!({"state": "failed", "message": message, "lines": lines})
        }
        Phase::Idle if installed(paths) => json!({"state": "installed"}),
        Phase::Idle => json!({"state": "missing"}),
    };
    let mut view = state;
    if let Value::Object(fields) = &mut view {
        fields.insert("version".to_string(), json!(VERSION_LABEL));
        fields.insert("repository".to_string(), json!(REPOSITORY));
    }
    view
}

/// Starts an install in the background unless one is running. Answers at once; Settings and the
/// panel follow it through `/api/readFreefall`.
pub(super) fn start(paths: &GxserverPaths) -> Result<(), String> {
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
            let outcome = run(&paths);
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

/// The PATH the install's tools run with: a gxserver started by launchd has almost none, and
/// Homebrew, uv and the Command Line Tools live in these folders.
fn tool_path(paths: &GxserverPaths) -> String {
    let home = &paths.home_dir;
    [
        home.join(".local/bin").display().to_string(),
        home.join(".cargo/bin").display().to_string(),
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
        "/usr/bin".to_string(),
        "/bin".to_string(),
        "/usr/sbin".to_string(),
        "/sbin".to_string(),
    ]
    .join(":")
}

fn find_tool(paths: &GxserverPaths, names: &[&str]) -> Option<PathBuf> {
    for folder in tool_path(paths).split(':') {
        for name in names {
            let candidate = Path::new(folder).join(name);
            if candidate.is_file() {
                return Some(candidate);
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
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env("PATH", tool_path(paths))
        .env("HOME", &paths.home_dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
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
    let candidates = ["python3.13", "python3.12", "python3.11", "python3"];
    for folder in tool_path(paths).split(':') {
        for name in candidates {
            let candidate = Path::new(folder).join(name);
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
                .status()
                .is_ok_and(|status| status.success());
            if ok {
                return Some(candidate);
            }
        }
    }
    None
}

/// The git the install runs: Apple's (checked for first, below) on a Mac, the one on PATH on Linux.
#[cfg(not(target_os = "linux"))]
fn git_program(_paths: &GxserverPaths) -> Result<PathBuf, Failure> {
    Ok(PathBuf::from("/usr/bin/git"))
}

#[cfg(target_os = "linux")]
fn git_program(paths: &GxserverPaths) -> Result<PathBuf, Failure> {
    find_tool(paths, &["git"]).ok_or_else(|| {
        Failure::plain(
            "Freefall needs git. Install it (sudo pacman -S git on Arch), then try again.",
        )
    })
}

#[cfg(target_os = "linux")]
fn check_platform_tools(paths: &GxserverPaths) -> Result<(), Failure> {
    if find_tool(paths, &["pw-record"]).is_none() {
        return Err(Failure::plain(
            "Freefall needs PipeWire's pw-record and pw-play for the microphone and its voice. Install pipewire (sudo pacman -S pipewire on Arch), then try again.",
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn check_platform_tools(_paths: &GxserverPaths) -> Result<(), Failure> {
    // Apple's Command Line Tools bring git and Swift. Without them /usr/bin/git opens Apple's
    // installer dialog, so check first and say what to run.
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

fn run(paths: &GxserverPaths) -> Result<(), Failure> {
    check_platform_tools(paths)?;
    let uv = find_tool(paths, &["uv"]);
    let python = if uv.is_some() {
        None
    } else {
        find_python(paths)
    };
    if uv.is_none() && python.is_none() {
        return Err(Failure::plain(if cfg!(target_os = "linux") {
            "Freefall needs Python 3.11 or newer, or uv. Install uv (sudo pacman -S uv on Arch) or Python, then try again."
        } else {
            "Freefall needs Python 3.11 or newer, or uv. Install uv (brew install uv) or Python (brew install python), then try again."
        }));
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
            REPOSITORY,
            PINNED_COMMIT,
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
    if head.trim() != PINNED_COMMIT {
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

    install_driver(paths)?;

    let record = json!({
        "commit": PINNED_COMMIT,
        "driver": driver_fingerprint(),
        "installedAt": chrono::Utc::now().to_rfc3339(),
    });
    std::fs::write(record_path(paths), record.to_string())
        .map_err(|error| Failure::plain(format!("Couldn't finish the install: {error}")))
}

/// Linux: the fork's `freefall-linux`, downloaded from its release and kept only when its SHA-256
/// is the pinned one.
#[cfg(target_os = "linux")]
fn install_driver(paths: &GxserverPaths) -> Result<(), Failure> {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::PermissionsExt;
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
        .get(LINUX_CLIENT_URL)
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
    if hex::encode(Sha256::digest(&bytes)) != LINUX_CLIENT_SHA256 {
        return Err(Failure::plain(
            "The downloaded helper isn't the one Ghostex checked, so it wasn't installed.",
        ));
    }
    let target = driver_path(paths);
    let folder = target.parent().unwrap_or(Path::new("."));
    let partial = folder.join("freefall-linux.partial");
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(&partial, &bytes))
        .and_then(|()| std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755)))
        .and_then(|()| std::fs::rename(&partial, &target))
        .map_err(|error| Failure::plain(format!("Couldn't save Freefall's helper: {error}")))?;
    step(
        paths,
        "Checking Freefall's helper",
        &target,
        &["control", "--help"],
        folder,
    )
    .or_else(|failure| {
        // `--help` prints the usage and exits 2; anything else means it can't run here.
        if failure
            .lines
            .iter()
            .any(|line| line.contains("usage: freefall-linux control"))
        {
            Ok(String::new())
        } else {
            Err(failure)
        }
    })?;
    Ok(())
}

/// Mac: the driver, built against Freefall's Swift package.
#[cfg(not(target_os = "linux"))]
fn install_driver(paths: &GxserverPaths) -> Result<(), Failure> {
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
    if !driver_path(paths).is_file() {
        return Err(Failure::plain(
            "The helper built, but its program is missing.",
        ));
    }
    Ok(())
}
