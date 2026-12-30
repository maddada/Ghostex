//! What each menu row does. Every action runs off the menu's thread, so a slow gxserver never
//! freezes the menu.

use std::{
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    client::{call, Hello},
    model::Action,
};

/// A command with no console window (Windows) and nothing on its output.
pub fn quiet_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Starts `program` so it outlives the helper (Restart server stops gxserver, which ends the
/// helper before the new gxserver starts).
fn detached(program: &Path, args: &[&str]) -> std::io::Result<()> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command.spawn().map(|_| ())
}

/// Opens the Ghostex app, or brings it to the front (`ghostex` with no arguments).
fn open_app(hello: &Hello) -> bool {
    quiet_command(&hello.ghostex)
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Retries `attempt` until it works or `limit` passes, opening the app first when it fails: the
/// app shows sessions and saves settings, so both wait for it when it was closed.
fn with_app_open(hello: &Hello, limit: Duration, attempt: impl Fn() -> bool) -> bool {
    if attempt() {
        return true;
    }
    open_app(hello);
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1500));
        if attempt() {
            return true;
        }
    }
    false
}

fn focus_session(hello: &Hello, project_id: &str, session_id: &str) -> bool {
    match call(
        hello,
        "/api/focusSession",
        json!({ "projectId": project_id, "sessionId": session_id }),
    ) {
        Ok(result) => result.get("shown").and_then(Value::as_bool) != Some(false),
        Err(_) => false,
    }
}

/// Runs `action`. Stop server must already be confirmed by the caller (the platform's window).
pub fn run(hello: &Hello, action: &Action) {
    let outcome = match action {
        Action::Open => open_app(hello),
        Action::OpenSession {
            project_id,
            session_id,
        } => with_app_open(hello, Duration::from_secs(30), || {
            focus_session(hello, project_id, session_id)
        }),
        Action::OpenComputerSession {
            server_id,
            project_id,
            session_id,
        } => with_app_open(hello, Duration::from_secs(30), || {
            call(
                hello,
                "/api/trayShowSession",
                json!({ "serverId": server_id, "projectId": project_id, "sessionId": session_id }),
            )
            .is_ok_and(|result| result.get("shown").and_then(Value::as_bool) != Some(false))
        }),
        // The app opens its update window there, which has to be in front (`atThisComputer`,
        // server/src/app_update/http.rs). The server answers without the app too, so only an answer
        // that has the app counts.
        Action::Update if cfg!(windows) => {
            open_app(hello);
            with_app_open(hello, Duration::from_secs(30), || {
                call(
                    hello,
                    "/api/appUpdateInstall",
                    json!({ "atThisComputer": true }),
                )
                .is_ok_and(|result| result["status"]["appConnected"] == true)
            })
        }
        Action::Update => call(hello, "/api/appUpdateInstall", json!({})).is_ok(),
        Action::StartAtLogin(on) => with_app_open(hello, Duration::from_secs(30), || {
            quiet_command(&hello.ghostex)
                .args([
                    "settings",
                    "set",
                    "startServerAtLogin",
                    if *on { "true" } else { "false" },
                ])
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        }),
        // Through the app, as `ghostex broadcast` saves settings with it.
        Action::Broadcast(on) => with_app_open(hello, Duration::from_secs(30), || {
            quiet_command(&hello.ghostex)
                .args(["broadcast", if *on { "on" } else { "off" }])
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        }),
        Action::Restart => detached(&hello.gxserver, &["restart"]).is_ok(),
        Action::Stop => call(hello, "/api/control/stop", json!({})).is_ok(),
    };
    if !outcome {
        eprintln!("[tray] {} did not work", action.id());
    }
}

/// Runs `action` on its own thread.
pub fn spawn(hello: &Hello, action: Action) {
    let hello = hello.clone();
    let _ = std::thread::Builder::new()
        .name("tray-action".to_string())
        .spawn(move || run(&hello, &action));
}

/// The confirm window's words for Stop server (the user's pick: Stop server asks in a small window).
pub fn stop_question(working: u32) -> (&'static str, String) {
    let detail = match working {
        0 => "No agents are working right now.".to_string(),
        1 => "1 agent is working right now.".to_string(),
        count => format!("{count} agents are working right now."),
    };
    ("Stop the server?", detail)
}
