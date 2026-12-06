//! Omarchy: a Ghostex widget on Omarchy's own bar (the flower and the number as bar text) instead
//! of a tray icon, which Omarchy shows small and inside a drawer. The helper installs the widget's
//! plugin into the user's Omarchy config, puts it on the bar the first time only (a widget the user
//! later takes off stays off), and writes what it shows into `$XDG_RUNTIME_DIR/ghostex-tray.json`.
//! The widget runs the rows the user picks through `ghostex-tray action`.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
    time::Duration,
};

use serde_json::json;

use crate::{
    actions,
    client::{self, Hello},
    model::{self, Snapshot},
};

const PLUGIN_ID: &str = "ghostex.tray";
const POLL: Duration = Duration::from_millis(2500);
/// In the state folder once the widget was put on the bar, so it is put there only once.
const PLACED_MARKER: &str = "tray-omarchy-placed";

const PLUGIN_FILES: [(&str, &[u8]); 4] = [
    (
        "manifest.json",
        include_bytes!("../../omarchy/ghostex.tray/manifest.json"),
    ),
    (
        "BarWidget.qml",
        include_bytes!("../../omarchy/ghostex.tray/BarWidget.qml"),
    ),
    (
        "flower.svg",
        include_bytes!("../../omarchy/ghostex.tray/flower.svg"),
    ),
    (
        "i18n/en.json",
        include_bytes!("../../omarchy/ghostex.tray/i18n/en.json"),
    ),
];

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

/// Omarchy's shell runs this user's bar: its command is here and its config folder exists.
pub fn detected() -> bool {
    on_path("omarchy-shell")
        && on_path("omarchy")
        && config_dir().is_some_and(|dir| dir.join("omarchy").is_dir())
}

fn state_path() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    runtime.join("ghostex-tray.json")
}

/// Writes `bytes` to `path` through a sibling file, so a reader never sees half of it.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path)
}

/// Copies the widget's files into the Omarchy plugins folder, leaving ones that already match
/// alone (the shell reloads a plugin on every change). Returns whether the plugin is new.
fn install_plugin() -> std::io::Result<bool> {
    let Some(config) = config_dir() else {
        return Err(std::io::Error::other("no config folder"));
    };
    let folder = config.join("omarchy").join("plugins").join(PLUGIN_ID);
    let new = !folder.join("manifest.json").is_file();
    for (name, bytes) in PLUGIN_FILES {
        let path = folder.join(name);
        if std::fs::read(&path).is_ok_and(|current| current == bytes) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_atomic(&path, bytes)?;
    }
    Ok(new)
}

fn omarchy(args: &[&str]) -> bool {
    std::process::Command::new("omarchy")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Enables the widget and puts it on the bar's right side, once.
fn place_once(state_dir: Option<&Path>, new: bool) {
    let marker = state_dir.map(|dir| dir.join(PLACED_MARKER));
    if !new && marker.as_ref().is_some_and(|marker| marker.is_file()) {
        return;
    }
    let _ = std::process::Command::new("omarchy-shell")
        .args(["shell", "rescanPlugins"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let enabled = omarchy(&["plugin", "enable", PLUGIN_ID]);
    let placed = omarchy(&["bar", "put", PLUGIN_ID, "--section", "right"]);
    if enabled && placed {
        if let Some(marker) = marker {
            let _ = std::fs::write(marker, b"");
        }
    } else {
        eprintln!("[tray] could not put the Ghostex widget on Omarchy's bar");
    }
}

fn state_json(hello: &Hello, helper: &Path, snapshot: &Snapshot) -> Vec<u8> {
    let (_, stop_detail) = actions::stop_question(snapshot.working);
    let state = json!({
        "schema": 1,
        "helper": helper,
        "gxserver": hello.gxserver,
        "ghostex": hello.ghostex,
        "working": snapshot.working,
        "needsYou": snapshot.needs_you,
        "tooltip": model::tooltip(snapshot),
        "stopDetail": stop_detail,
        "menu": model::menu(snapshot),
    });
    serde_json::to_vec(&state).unwrap_or_default()
}

pub fn run(hello: Hello, quit: mpsc::Receiver<()>) -> Result<(), String> {
    let new = install_plugin()
        .map_err(|error| format!("could not install the Omarchy widget: {error}"))?;
    place_once(hello.state_dir.as_deref(), new);
    let helper = std::env::current_exe().map_err(|error| error.to_string())?;
    let path = state_path();
    let mut last = Vec::new();
    loop {
        let snapshot = client::fetch(&hello);
        let state = state_json(&hello, &helper, &snapshot);
        if state != last {
            if let Err(error) = write_atomic(&path, &state) {
                eprintln!("[tray] could not write {}: {error}", path.display());
            }
            last = state;
        }
        match quit.recv_timeout(POLL) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => {
                // No file, no widget: Ghostex's server is not running.
                let _ = std::fs::remove_file(&path);
                return Ok(());
            }
        }
    }
}
