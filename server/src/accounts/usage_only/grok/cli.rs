//! Grok Build's non-interactive plan report. No session id, prompt or login command.
use std::{path::Path, time::Duration};

use serde_json::Value;

use super::{
    dollars, http, instant, Detail, Failure, Reading, UsageWindow, EXPIRED, NO_USAGE, SIGNED_OUT,
    TEAM,
};
use crate::managed_tools::run::{job_path, output_within, Unfinished};

/// CDXC:AgentProviders 2026-12-13 WHY:
/// GitHub #1608: Grok Build 2.0.21 [unified] can report a quota without a
/// sign-in in either legacy scope. An explicit sign-out must not resurrect a
/// different legacy login, and a transient failure must keep the last reading.
///
/// `folder` is the Grok folder of one saved account (accounts/grok_homes.rs); `None` reads the
/// folder gxserver's own environment names.
pub(super) fn read(folder: Option<&Path>) -> Result<Option<Reading>, Failure> {
    let Some(command) = command(&["usage", "--json"], folder) else {
        return Ok(None);
    };
    let output = match output_within(command, Duration::from_secs(10)) {
        Ok(output) => output,
        // Resolution succeeded. A broken interpreter or an inaccessible binary
        // says nothing about the CLI's login, even when no legacy file exists.
        Err(Unfinished::Start) => {
            return Err(Failure::Unavailable(
                "Ghostex couldn't start Grok Build. Check the installation and try again.".into(),
            ))
        }
        Err(Unfinished::TimedOut(_)) => {
            return Err(Failure::Unavailable(
                "Grok Build took too long to report usage. Try again shortly.".into(),
            ))
        }
    };

    parse(output.status.success(), &output.stdout, &output.stderr)
}

/// Whether Grok Build says `folder` is signed in (`grok models`, which renews a token that ran
/// out); `None` when it could not say.
pub(super) fn signed_in(folder: &Path) -> Option<bool> {
    let output =
        output_within(command(&["models"], Some(folder))?, Duration::from_secs(20)).ok()?;
    let text = format!("{}\n{}", output.stdout, output.stderr).to_ascii_lowercase();
    if text.contains("not authenticated") {
        Some(false)
    } else {
        output.status.success().then_some(true)
    }
}

/// The installed Grok Build with `args`, outside any project; `None` when it isn't installed.
fn command(args: &[&str], folder: Option<&Path>) -> Option<std::process::Command> {
    let home = crate::resume_lookup::home_dir();
    let program = crate::agent_cli::catalog::CATALOG
        .iter()
        .find(|agent| agent.agent_id == "grok")
        .and_then(|agent| {
            crate::agent_cli::process::resolve_agent(
                &agent.binary,
                &agent.install_dirs(&home),
                &home,
            )
        })?;

    // Use the same installed CLI as Settings, outside any project. Do not pass
    // gxserver's credentials, agent API keys or a Ghostex session to the probe.
    let mut command = crate::platform::process::background_command(program);
    command
        .args(args)
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", job_path(&[]))
        .env("NO_COLOR", "1")
        .env("GROK_DISABLE_AUTOUPDATER", "1");
    if std::env::var_os("GROK_CLI_CHAT_PROXY_BASE_URL").is_some() {
        command.env("GROK_CLI_CHAT_PROXY_BASE_URL", super::proxy());
    }
    for key in [
        "GROK_HOME",
        "LANG",
        "USER",
        "TMPDIR",
        "TZ",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "NO_PROXY",
        "https_proxy",
        "http_proxy",
        "no_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        #[cfg(windows)]
        "SystemRoot",
        #[cfg(windows)]
        "ComSpec",
        #[cfg(windows)]
        "PATHEXT",
        #[cfg(windows)]
        "APPDATA",
        #[cfg(windows)]
        "LOCALAPPDATA",
        #[cfg(windows)]
        "TEMP",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    command
        .env("USERPROFILE", &home)
        .env("NoDefaultCurrentDirectoryInExePath", "1");
    let own = super::grok_home();
    let inherited = std::env::var_os("GROK_HOME").is_some();
    if let Some(folder) = folder.or(inherited.then_some(own.as_path())) {
        command.env("GROK_HOME", folder);
    }
    Some(command)
}

fn parse(success: bool, stdout: &str, stderr: &str) -> Result<Option<Reading>, Failure> {
    let reply = serde_json::from_str::<Value>(stdout.trim()).unwrap_or(Value::Null);
    let status = reply["status"].as_str().unwrap_or_default();
    if success && status == "ok" {
        return quota(&reply).map(Some);
    }
    // Never surface or log stdout/stderr. Older releases print plain English
    // on stderr and some deployments report a team limit on stdout with exit 0.
    let message = [
        stderr,
        reply["message"].as_str().unwrap_or_default(),
        reply["error"].as_str().unwrap_or_default(),
        if reply.is_null() { stdout } else { "" },
    ]
    .join("\n")
    .to_ascii_lowercase();
    // A proxy can also demand authentication (HTTP 407). Only the CLI's
    // explicit sign-out responses invalidate an otherwise good reading.
    if message.contains("proxy authentication required") || reply["statusCode"] == 407 {
        return Err(Failure::Unavailable(NO_USAGE.into()));
    }
    let signed_out = message.lines().any(|line| {
        let line = line.trim();
        let line = line.strip_prefix("error:").unwrap_or(line).trim_start();
        let line = line
            .strip_prefix("you are ")
            .or_else(|| line.strip_prefix("you're "))
            .unwrap_or(line);
        line.starts_with("not signed in") || line.starts_with("not logged in")
    });
    if matches!(
        status,
        "signedOut"
            | "signed_out"
            | "notSignedIn"
            | "not_signed_in"
            | "notLoggedIn"
            | "not_logged_in"
            | "unauthenticated"
            | "loginRequired"
    ) || signed_out
    {
        return Err(Failure::NeedsSignIn(SIGNED_OUT.into()));
    }
    if status == "expired"
        || message.contains("login expired")
        || message.contains("sign-in has expired")
    {
        return Err(Failure::NeedsSignIn(EXPIRED.into()));
    }
    if matches!(status, "managedByTeam" | "teamManaged")
        || message.contains("usage limits are managed by your team")
    {
        return Err(Failure::Unavailable(TEAM.into()));
    }
    if status == "unsupported"
        || message.contains("can't show your plan's usage here yet")
        || message.contains("can't report usage yet")
        || (message.contains("usage")
            && [
                "unknown command",
                "unknown subcommand",
                "unrecognized subcommand",
                "no such command",
                "invalid subcommand",
                "invalid choice",
                "unsupported command",
                "usage is not supported",
            ]
            .iter()
            .any(|word| message.contains(word)))
        || (message.contains("--json")
            && [
                "unknown option",
                "unknown flag",
                "unrecognized",
                "unexpected argument",
                "no such option",
                "unsupported",
                "not supported",
            ]
            .iter()
            .any(|word| message.contains(word)))
    {
        return Ok(None);
    }
    Err(Failure::Unavailable(NO_USAGE.into()))
}

// A plan label goes to every client. Never copy arbitrary CLI text into it.
fn plan_label(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "free" => Some("Free"),
        "supergrok" => Some("SuperGrok"),
        "heavy" | "supergrok heavy" | "supergrok_heavy" | "supergrok-heavy" | "supergrokheavy" => {
            Some("SuperGrok Heavy")
        }
        "the x subscription" => Some("The X Subscription"),
        _ => None,
    }
}

fn quota(reply: &Value) -> Result<Reading, Failure> {
    let invalid = || Failure::Unavailable(NO_USAGE.into());
    // The CLI's top-level percentage is already on a 0–100 scale. In
    // particular, a missing reading is different from a reported zero.
    let used_percent = http::number(&reply["usedPercent"])
        .filter(|p| (0.0..=100.0).contains(p))
        .ok_or_else(invalid)?;
    let (id, label, limit_window_seconds) = match &reply["period"] {
        Value::String(period) if period.eq_ignore_ascii_case("weekly") => {
            ("sevenDay", "7d", Some(7 * 86_400))
        }
        Value::String(period) if period.eq_ignore_ascii_case("monthly") => ("month", "Mo", None),
        // A Free plan can give a reset without naming a period.
        Value::Null => ("usage", "Usage", None),
        _ => return Err(invalid()),
    };
    let resets_at = match &reply["resetsAt"] {
        Value::Null => None,
        at => Some(
            instant(at)
                .ok_or_else(invalid)?
                .with_timezone(&chrono::Utc)
                .to_rfc3339(),
        ),
    };
    let pay = &reply["payAsYouGo"];
    let mut details = Vec::new();
    if let (Some(used), Some(limit)) = (
        http::number(&pay["usedCents"]),
        http::number(&pay["limitCents"]),
    ) {
        if used >= 0.0 && limit > 0.0 {
            details.push(Detail::new(
                "Pay as you go",
                format!("{} of {}", dollars(used), dollars(limit)),
            ));
        }
    }
    Ok(Reading {
        usage: vec![UsageWindow {
            id: id.into(),
            label: label.into(),
            used_percent,
            limit_window_seconds,
            resets_at,
            model: None,
        }],
        plan: reply["plan"]
            .as_str()
            .and_then(plan_label)
            .map(str::to_string),
        details,
    })
}
