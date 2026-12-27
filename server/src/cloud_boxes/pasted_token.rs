//! A Claude account's one-year token that the user already has and pastes, instead of making a new
//! one with `claude setup-token` (agent_logins.rs): cleaned, tried once, then saved where a made one
//! goes.
//!
//! CDXC:AgentProviders 2026-12-27 DECISION:
//! User, about a page that only offered the sign-in: "i can't add token i already have … let me just
//! enter my token without going to sign in i already have one". So pasting is offered beside making
//! one everywhere a token is added, and opens no browser.
//!
//! CDXC:Security 2026-12-27 WHY:
//! The token reaches Claude in its environment, never as an argument, in a config folder of its own
//! that is deleted afterwards. What Claude prints is only looked at here: no answer, error or log
//! line carries it or the token.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use super::agent_logins::{drop_run, ends_after, update_store, Token, Uses, CLAUDE_TOKEN_PREFIX};
use crate::platform::process::{background_command, run_bounded, Keep, RunLimits};
use crate::server::AppState;

const CHECK_TIMEOUT: Duration = Duration::from_secs(45);
const NOT_A_TOKEN: &str =
    "That isn't a long-lasting Claude token. Copy the whole token, it starts with sk-ant-oat.";
const REFUSED: &str =
    "Claude didn't accept this token. Check that you copied all of it, or make a new one.";
const TOKEN_OVER: &str = "This token has ended. Make a new one.";
const NOT_CHECKED: &str =
    "Ghostex couldn't check the token with Claude, so it wasn't saved. Try again in a moment.";
const NO_CLAUDE: &str =
    "Claude Code isn't installed on this computer, so Ghostex can't check the token. Install it, then try again.";

/// Everything Claude reads a login or another server from, so only the pasted token is tried.
const OTHER_LOGINS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_SECURESTORAGE_CONFIG_DIR",
];

/// Tries `pasted` and saves it as the account's token, for boxes or for this account's computers.
/// `made_on` is the day it was made ("2026-05-03"), when the user knows it. The token before it
/// stays unless this one works. An error is a sentence for the user. Blocking.
pub(crate) fn save(
    state: &Arc<AppState>,
    account_id: &str,
    email: &str,
    pasted: &str,
    made_on: Option<&str>,
    boxes: bool,
) -> Result<(), String> {
    let value = clean(pasted).ok_or(NOT_A_TOKEN)?;
    let made_on = made_on.map(|day| made_day(day, Utc::now())).transpose()?;
    check(&state.paths.home_dir, &value, email)?;
    let token = Token {
        made_at: crate::domain::params::now_iso(),
        made_on: Some(made_on.map(|at| at.to_rfc3339()).unwrap_or_default()),
        sealed: crate::vault::seal(&state.paths, &value)?,
    };
    let uses = if boxes { Uses::BOXES } else { Uses::COMPUTERS };
    // An approval still open in the browser would replace this token once it is finished.
    let uses = drop_run(account_id).map_or(uses, |asked| asked.with(uses));
    update_store(&state.paths, |store| {
        store.put_token(account_id, &token, uses)
    })?;
    crate::accounts::long_token::wake();
    super::logins_changed(state);
    Ok(())
}

/// The token without the spaces, line breaks and quotes a copy brings along.
fn clean(pasted: &str) -> Option<String> {
    let text: String = pasted
        .chars()
        .filter(|ch| ch.is_ascii_graphic() && !matches!(ch, '"' | '\'' | '`'))
        .collect();
    let whole = text.starts_with(CLAUDE_TOKEN_PREFIX)
        && text.len() > CLAUDE_TOKEN_PREFIX.len() + 20
        && text.len() <= 2048
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'));
    whole.then_some(text)
}

/// The day the user gave, as noon UTC, so it reads as the same day in every time zone.
fn made_day(day: &str, now: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    let made = NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d")
        .ok()
        .and_then(|day| day.and_hms_opt(12, 0, 0))
        .ok_or("Pick the day the token was made, or leave it empty.")?
        .and_utc();
    // A day ahead of UTC is still today somewhere.
    if made > now + chrono::Duration::days(1) {
        return Err("That day hasn't come yet. Pick the day the token was made.".to_string());
    }
    if ends_after(made) <= now {
        return Err(
            "A token made on that day has ended by now. Check the day, or make a new token."
                .to_string(),
        );
    }
    Ok(made)
}

/// Sends one short message with the token, the way a chat on it would.
fn check(home: &Path, token: &str, email: &str) -> Result<(), String> {
    let claude = crate::accounts::helpers::probe_executable(home, "claude").ok_or(NO_CLAUDE)?;
    let folder = tempfile::Builder::new()
        .prefix("ghostex-token-check-")
        .tempdir()
        .map_err(|_| NOT_CHECKED)?;
    let mut command = background_command(claude);
    for name in OTHER_LOGINS {
        command.env_remove(name);
    }
    command
        .args(["-p", "Reply with the single word OK.", "--model", "haiku"])
        .args(["--output-format", "json", "--max-turns", "1"])
        .current_dir(folder.path())
        .env("CLAUDE_CONFIG_DIR", folder.path())
        .env("CLAUDE_CODE_OAUTH_TOKEN", token)
        // Without this, Claude tries again for minutes while the servers can't be reached.
        .env("CLAUDE_CODE_MAX_RETRIES", "0")
        .env("DISABLE_AUTOUPDATER", "1");
    let limits = RunLimits {
        timeout: CHECK_TIMEOUT,
        stdin: None,
        stdout: Keep::Head(256 * 1024),
        stderr: Keep::Head(16 * 1024),
    };
    let output = run_bounded(command, limits).map_err(|_| NOT_CHECKED)?;
    verdict(&String::from_utf8_lossy(&output.stdout))?;
    match told_email(folder.path()) {
        Some(told) if !email.is_empty() && !told.eq_ignore_ascii_case(email) => Err(
            "This token belongs to another Claude account. Add it on that account's page."
                .to_string(),
        ),
        _ => Ok(()),
    }
}

/// What Claude's answer (`--output-format json`) says about the token.
fn verdict(stdout: &str) -> Result<(), String> {
    let answer = stdout
        .lines()
        .filter(|line| line.starts_with('{'))
        .find_map(|line| serde_json::from_str::<Value>(line).ok())
        .ok_or(NOT_CHECKED)?;
    match answer["api_error_status"].as_u64() {
        // At its limit: Claude knows the token.
        Some(429) => Ok(()),
        Some(401 | 403) => {
            let said = answer["result"].as_str().unwrap_or_default();
            Err(if said.contains("expired") {
                TOKEN_OVER
            } else {
                REFUSED
            }
            .to_string())
        }
        None if answer["is_error"] == false => Ok(()),
        _ => Err(NOT_CHECKED.to_string()),
    }
}

/// The account the token belongs to, when Claude noted it. Claude Code 2.1.358 notes none for a
/// token, so the pages say that it can't be told.
fn told_email(config: &Path) -> Option<String> {
    let text = std::fs::read_to_string(config.join(".claude.json")).ok()?;
    let config: Value = serde_json::from_str(&text).ok()?;
    let email = config["oauthAccount"]["emailAddress"].as_str()?;
    (!email.is_empty()).then(|| email.to_string())
}
