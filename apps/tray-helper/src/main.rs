//! `ghostex-tray`: Ghostex's tray icon. gxserver starts it with `run` and writes one hello line
//! on its stdin (server/src/tray/supervisor.rs); it ends when gxserver closes that pipe. The
//! Omarchy bar widget runs `action <id>` for the row the user picked.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod actions;
mod client;
mod icon;
mod model;
mod platform;

use std::{
    io::{BufRead as _, Read as _},
    path::PathBuf,
    sync::mpsc,
};

use client::Hello;
use model::Action;

/// The hello protocol this helper reads (`TRAY_PROTOCOL` in server/src/tray/supervisor.rs).
const HELLO_PROTOCOL: u32 = 1;

fn run() -> Result<(), String> {
    let mut stdin = std::io::stdin().lock();
    let mut line = String::new();
    stdin
        .read_line(&mut line)
        .map_err(|error| format!("no hello from gxserver: {error}"))?;
    let hello: Hello =
        serde_json::from_str(line.trim()).map_err(|error| format!("unreadable hello: {error}"))?;
    if hello.protocol != HELLO_PROTOCOL {
        return Err(format!(
            "hello protocol {} is not {HELLO_PROTOCOL}",
            hello.protocol
        ));
    }
    drop(stdin);
    // gxserver holds the pipe open while it wants the icon; it closes when gxserver stops.
    let (quit, quit_receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = std::io::stdin().lock().read_to_end(&mut sink);
        let _ = quit.send(());
    });
    platform::run(hello, quit_receiver)
}

fn flag(args: &[String], name: &str) -> Option<PathBuf> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .map(PathBuf::from)
}

/// One row picked in the Omarchy widget. Stop server was already confirmed there.
fn action(args: &[String]) -> Result<(), String> {
    let id = args.first().ok_or("which action?")?;
    let action = Action::from_id(id).ok_or_else(|| format!("unknown action {id}"))?;
    let gxserver = flag(args, "--gxserver").ok_or("--gxserver is missing")?;
    let ghostex = flag(args, "--ghostex").ok_or("--ghostex is missing")?;
    let hello = Hello::from_endpoint(&gxserver, &ghostex).ok_or("gxserver is not running")?;
    actions::run(&hello, &action);
    Ok(())
}

fn render_preview(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    for size in [12u32, 16, 22, 24, 32] {
        for count in [0u32, 1, 12, 100] {
            let icon = icon::flower_with_badge(size, [255, 255, 255], count);
            let _ = std::fs::write(
                dir.join(format!("badge-{size}-{count}.png")),
                icon::png(&icon),
            );
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.first().map(String::as_str) {
        Some("run") => run(),
        Some("action") => action(&args[1..]),
        Some("render-preview") => {
            render_preview(PathBuf::from(
                args.get(1).cloned().unwrap_or_else(|| ".".into()),
            ));
            Ok(())
        }
        _ => Err("usage: ghostex-tray run | action <id> --gxserver <path> --ghostex <path>".into()),
    };
    if let Err(error) = outcome {
        eprintln!("[tray] {error}");
        std::process::exit(1);
    }
}
