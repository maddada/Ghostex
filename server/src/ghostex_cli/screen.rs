//! `ghostex screen`: open, inspect, switch displays, capture, wait, and (when opt-in agent
//! access is enabled) drive a computer's screen.

use base64::Engine as _;
use serde_json::{json, Map, Value};

use crate::ghostex_cli::actions::send_gxserver_cli_action;
use crate::ghostex_cli::args::parse_args;
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

const USAGE: &str = "Usage:
  ghostex screen open [--machine <id>] [--viewer-url <url>]
  ghostex screen status [--computer <name>] [--json]
  ghostex screen enable [--computer <name>] [--json]
  ghostex screen disable [--computer <name>] [--json]
  ghostex screen stop [--computer <name>] [--json]
  ghostex screen displays [--switch <id>] [--computer <name>] [--json]
  ghostex screen screenshot --out <path> [--computer <name>] [--json]
  ghostex screen wait [--idle <ms> | --change] [--region x,y,w,h] [--since <seq>] [--timeout <ms>] [--json]
  ghostex screen click <x> <y> [--button left|right|middle] [--double]
  ghostex screen move <x> <y>
  ghostex screen type <text>
  ghostex screen key <key>
  ghostex screen scroll <dx> <dy>

Remote screen must be enabled (remoteScreenEnabled). Screenshot, wait and input also require
agent access (remoteScreenAgentAccess).

enable and disable turn Remote screen on or off on this computer, or with --computer on another of
your computers connected to this one. Run them in your own terminal or over SSH: agent sessions
and Ghostex terminal panes are refused.";

pub fn screen_command(args: &[String]) -> CliResult<()> {
    let (verb, rest) = args
        .split_first()
        .map(|(v, r)| (v.as_str(), r))
        .unwrap_or(("", &[]));
    if !matches!(verb, "" | "help" | "--help" | "-h" | "enable" | "disable")
        && !super::args::asks_for_help(rest)
    {
        super::computers::refuse_other_computer(rest, &format!("ghostex screen {verb}"))?;
    }
    match verb {
        "open" => open_command(rest),
        "status" => status_command(rest),
        "stop" => stop_command(rest),
        "enable" => switch_command(rest, true),
        "disable" => switch_command(rest, false),
        "displays" => displays_command(rest),
        "screenshot" => screenshot_command(rest),
        "wait" => wait_command(rest),
        "click" => click_command(rest),
        "move" => move_command(rest),
        "type" => type_command(rest),
        "key" => key_command(rest),
        "scroll" => scroll_command(rest),
        "" | "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown screen command \"{other}\".\n\n{USAGE}"
        ))),
    }
}

fn open_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let mut payload = Map::new();
    for (flag, key) in [("machine", "machineId"), ("viewerUrl", "viewerUrl")] {
        if let Some(value) = parsed.flags.text(flag) {
            let value = value.trim();
            if !value.is_empty() {
                payload.insert(key.into(), Value::from(value));
            }
        }
    }
    let result =
        send_gxserver_cli_action("openRemoteScreen", &Value::Object(payload), &parsed.flags)?;
    let answer = result.get("result").unwrap_or(&result);
    if answer.get("ok").and_then(Value::as_bool) == Some(false) {
        let error = answer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("The app did not open it.");
        return Err(CliError::Other(error.to_string()));
    }
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        println!("Opening the screen in its own window.");
    }
    Ok(())
}

fn status_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let result = call_gxserver_rpc("/api/remoteScreenStatus", &json!({}), &parsed.flags)?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        let enabled = result
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let running = result
            .get("running")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let locked = result
            .get("locked")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let platform = result
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        println!("Remote screen: enabled={enabled} running={running} locked={locked} platform={platform}");
        if let Some(line) = format_mic_driver_status_line(&result) {
            println!("{line}");
        }
    }
    Ok(())
}

fn format_mic_driver_status_line(status: &Value) -> Option<String> {
    let driver = status.get("micDriver")?.as_object()?;
    let ready = driver.get("ready").and_then(Value::as_bool) == Some(true);
    let installed = driver.get("driverInstalled").and_then(Value::as_bool) == Some(true);
    let loaded = driver.get("driverLoaded").and_then(Value::as_bool) == Some(true);
    let device_name = driver
        .get("deviceName")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let hint = driver
        .get("installHint")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    const RELOAD_FALLBACK_HINT: &str = "Installed, but this Mac has not picked it up yet. Click Restart sound in Settings > Devices > Remote screen: sound stops for a moment, so calls and music cut off and apps that were using sound may need reopening. If it still is not there afterwards, restart this Mac to finish.";

    // Only a Mac has the driver this hint is about; on Linux the microphone appears by itself when a
    // screen opens.
    let on_mac = driver.get("platform").and_then(Value::as_str) == Some("macos");

    if loaded || (ready && !on_mac && hint.is_none()) {
        Some("Ghostex Microphone: ready.".to_string())
    } else if installed && ready {
        let detail = hint.unwrap_or(RELOAD_FALLBACK_HINT);
        Some(match device_name {
            Some(name) => format!("Ghostex Microphone: ready (using {name}). {detail}"),
            None => format!("Ghostex Microphone: ready. {detail}"),
        })
    } else if installed {
        let detail = hint.unwrap_or(RELOAD_FALLBACK_HINT);
        Some(format!("Ghostex Microphone: {detail}"))
    } else if ready {
        Some(match device_name {
            Some(name) => format!("Ghostex Microphone: ready (using {name})."),
            None => "Ghostex Microphone: ready.".to_string(),
        })
    } else {
        Some("Ghostex Microphone: not installed.".to_string())
    }
}

/// `ghostex screen enable|disable`: `/api/remoteScreenSwitch`, here or (with `--computer`) through
/// that computer's relay (CDXC:RemoteScreen 2026-12-14 in remote_screen/switch.rs).
fn switch_command(args: &[String], on: bool) -> CliResult<()> {
    let parsed = parse_args(args);
    if !parsed.rest.is_empty() {
        return Err(CliError::Other(format!(
            "screen {} does not accept positional arguments.\n\n{USAGE}",
            if on { "enable" } else { "disable" }
        )));
    }
    let mut flags = parsed.flags.clone();
    // The switch is saved through the app (or gxserver, without one) and confirmed from the file.
    flags.insert_text("timeout", "45000");
    let result = call_gxserver_rpc(
        crate::remote_screen::REMOTE_SCREEN_SWITCH_ENDPOINT,
        &json!({ "action": "set", "on": on }),
        &flags,
    )
    .map_err(|error| match error {
        CliError::Rpc { message, response }
            if parsed.flags.text("computer").is_some()
                && message.contains(crate::remote_screen::REMOTE_SCREEN_SWITCH_ENDPOINT)
                && message.contains("can't use") =>
        {
            CliError::Rpc {
                message: format!(
                    "{message}\nGhostex on that computer, or on this one, is older than this command: update it, or run `ghostex screen enable` there over SSH."
                ),
                response,
            }
        }
        other => other,
    })?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else {
        let computer = result
            .get("computer")
            .and_then(Value::as_str)
            .unwrap_or("this computer");
        let enabled = result.get("enabled").and_then(Value::as_bool) == Some(true);
        println!(
            "Remote screen is now {} for {computer}.",
            if enabled { "on" } else { "off" }
        );
    }
    Ok(())
}

fn stop_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let result = call_gxserver_rpc(
        "/api/remoteScreenStop",
        &json!({ "force": true }),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if result
        .get("stopped")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        println!("Stopped sharing the screen.");
    } else {
        println!("The screen was not being shared.");
    }
    Ok(())
}

fn displays_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let mut params = Map::new();
    if let Some(id) = parsed
        .flags
        .text("switch")
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        params.insert("id".into(), Value::from(id));
    }
    let result = call_gxserver_rpc(
        "/api/remoteScreenDisplays",
        &Value::Object(params),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    } else if let Some(available) = result.get("available").and_then(Value::as_array) {
        let selected = result.get("selected").and_then(Value::as_u64).unwrap_or(0);
        for d in available {
            let id = d.get("id").and_then(Value::as_u64).unwrap_or(0);
            let name = d.get("name").and_then(Value::as_str).unwrap_or("Display");
            let mark = if id == selected { "*" } else { " " };
            println!("{mark} {id}: {name}");
        }
    } else {
        print_json(&result);
    }
    Ok(())
}

fn screenshot_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let out_raw = parsed.flags.text("out");
    let out_path = out_raw
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliError::Other("Pass --out <path> to save the screenshot.".into()))?;
    let result = call_gxserver_rpc("/api/remoteScreenScreenshot", &json!({}), &parsed.flags)?;
    let b64 = result
        .get("pngBase64")
        .and_then(Value::as_str)
        .ok_or_else(|| CliError::Other("Server did not return screenshot data.".into()))?;
    let png = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| CliError::Other(format!("Decode screenshot PNG: {e}")))?;
    std::fs::write(out_path, &png)
        .map_err(|e| CliError::Other(format!("Write {out_path}: {e}")))?;
    if parsed.flags.truthy("json") {
        print_json(&json!({
            "path": out_path,
            "bytes": png.len(),
            "seq": result.get("seq"),
        }));
    } else {
        println!("Saved screenshot to {out_path} ({} bytes).", png.len());
    }
    Ok(())
}

fn wait_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let mut params = Map::new();
    if parsed.flags.truthy("change") {
        params.insert("change".into(), Value::from(true));
    }
    for flag in ["idle", "since", "timeout"] {
        if let Some(n) = parsed
            .flags
            .text(flag)
            .and_then(|v| v.trim().parse::<u64>().ok())
        {
            params.insert(flag.into(), Value::from(n));
        }
    }
    if let Some(region) = parsed
        .flags
        .text("region")
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        params.insert("region".into(), Value::from(region));
    }
    let result = call_gxserver_rpc(
        "/api/remoteScreenWait",
        &Value::Object(params),
        &parsed.flags,
    )?;
    print_json(&result);
    Ok(())
}

fn click_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let x: i64 = parsed
        .rest
        .first()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Other("Usage: ghostex screen click <x> <y>".into()))?;
    let y: i64 = parsed
        .rest
        .get(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Other("Usage: ghostex screen click <x> <y>".into()))?;
    let action = if parsed.flags.truthy("double") {
        "doubleClick"
    } else {
        "click"
    };
    let button = parsed
        .flags
        .text("button")
        .unwrap_or_else(|| "left".to_string());
    let result = call_gxserver_rpc(
        "/api/remoteScreenInput",
        &json!({ "action": action, "x": x, "y": y, "button": button }),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    }
    Ok(())
}

fn move_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let x: i64 = parsed
        .rest
        .first()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Other("Usage: ghostex screen move <x> <y>".into()))?;
    let y: i64 = parsed
        .rest
        .get(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Other("Usage: ghostex screen move <x> <y>".into()))?;
    let result = call_gxserver_rpc(
        "/api/remoteScreenInput",
        &json!({ "action": "move", "x": x, "y": y }),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    }
    Ok(())
}

fn type_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let text = parsed.rest.join(" ");
    if text.is_empty() {
        return Err(CliError::Other("Usage: ghostex screen type <text>".into()));
    }
    let result = call_gxserver_rpc(
        "/api/remoteScreenInput",
        &json!({ "action": "type", "text": text }),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    }
    Ok(())
}

fn key_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let key = parsed
        .rest
        .first()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliError::Other("Usage: ghostex screen key <key>".into()))?;
    let result = call_gxserver_rpc(
        "/api/remoteScreenInput",
        &json!({ "action": "key", "key": key }),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    }
    Ok(())
}

fn scroll_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let dx: f64 = parsed
        .rest
        .first()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Other("Usage: ghostex screen scroll <dx> <dy>".into()))?;
    let dy: f64 = parsed
        .rest
        .get(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::Other("Usage: ghostex screen scroll <dx> <dy>".into()))?;
    let result = call_gxserver_rpc(
        "/api/remoteScreenInput",
        &json!({ "action": "scroll", "dx": dx, "dy": dy }),
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        print_json(&result);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_keeps_fallback_ready_with_reload_hint_when_driver_installed_not_loaded() {
        let payload = json!({
            "micDriver": {
                "ready": true,
                "driverInstalled": true,
                "driverLoaded": false,
                "deviceName": "BlackHole 2ch",
                "installHint": "Installed, but this Mac has not picked it up yet. Click Restart sound in Settings > Devices > Remote screen (takes a moment and cuts off calls and music). If it still is not there afterwards, restart this Mac to finish."
            }
        });
        let line = format_mic_driver_status_line(&payload).expect("status line");
        assert!(line.contains("ready (using BlackHole 2ch)"), "{line}");
        assert!(line.contains("Restart sound"), "{line}");
    }
}
