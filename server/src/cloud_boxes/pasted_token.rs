//! Trying a one-year token with one short message ([`check`]), and a Claude account's token that the
//! user already has and pastes instead of making a new one with `claude setup-token`
//! (agent_logins.rs): cleaned, tried, then saved where a made one goes.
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use super::agent_logins::{drop_run, ends_after, update_store, Token, Uses, CLAUDE_TOKEN_PREFIX};
use crate::platform::process::{background_command, run_bounded, Keep, RunLimits};
use crate::server::AppState;

const CHECK_TIMEOUT: Duration = Duration::from_secs(45);
/// How often a token that was just made is tried while Claude can't be reached, and how long after
/// each other.
const MADE_TRIES: u32 = 4;
const MADE_TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);
const NOT_A_TOKEN: &str =
    "That isn't a one-year Claude token. Copy the whole token, it starts with sk-ant-oat.";
const REFUSED: &str =
    "Claude didn't accept this token. Check that you copied all of it, or make a new one.";
/// The wizard's page says this in its own words.
pub(crate) const NOT_ACCEPTED: &str = "Claude didn't accept it. Nothing has changed, try again.";
const TOKEN_OVER: &str = "This token has ended. Make a new one.";
const NOT_CHECKED: &str =
    "Ghostex couldn't check the token with Claude, so it wasn't saved. Try again in a moment.";
const NO_CLAUDE: &str =
    "Claude Code isn't installed on this computer, so Ghostex can't check the token. Install it, then try again.";

/// Everything Claude reads a login or another server from, so only the pasted token is tried.
pub(crate) const OTHER_LOGINS: &[&str] = &[
    "CLAUDE_CODE_OAUTH_TOKEN",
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
    (email, organization): (&str, &str),
    pasted: &str,
    made_on: Option<&str>,
    boxes: bool,
) -> Result<(), String> {
    let value = clean(pasted).ok_or(NOT_A_TOKEN)?;
    let made_on = made_on.map(|day| made_day(day, Utc::now())).transpose()?;
    let checked = check(&state.paths.home_dir, &value)?;
    let another = checked
        .email
        .as_deref()
        .is_some_and(|told| !email.is_empty() && !told.eq_ignore_ascii_case(email))
        || checked
            .organization
            .as_deref()
            .is_some_and(|told| !organization.is_empty() && told != organization);
    if another {
        return Err(
            "This token belongs to another Claude account. Add it on that account's page."
                .to_string(),
        );
    }
    let token = Token {
        made_at: crate::domain::params::now_iso(),
        made_on: Some(made_on.map(|at| at.to_rfc3339()).unwrap_or_default()),
        sealed: crate::vault::seal(&state.paths, &value)?,
        sure: !organization.is_empty() && checked.organization.as_deref() == Some(organization),
    };
    let uses = if boxes { Uses::BOXES } else { Uses::COMPUTERS };
    // An approval still open in the browser would replace this token once it is finished.
    let uses = drop_run(account_id).map_or(uses, |asked| asked.with(uses));
    update_store(&state.paths, |store| {
        store.put_token(account_id, &token, uses)
    })?;
    note_limits(account_id, &checked);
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

/// What Claude said about a token that works.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Checked {
    /// The account's email, which Claude Code 2.1.358 doesn't tell for a token.
    email: Option<String>,
    /// The organization it answers for.
    pub(crate) organization: Option<String>,
    /// The limits it named, by its own names ("5h", "7d", "7d_oi").
    pub(crate) limits: Vec<CheckedLimit>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CheckedLimit {
    pub(crate) window: String,
    /// 0 to 1, and more once the limit is passed.
    pub(crate) used: f64,
    pub(crate) resets_at: Option<DateTime<Utc>>,
}

/// The limits an answer named, as a reading of the account the token belongs to.
pub(super) fn note_limits(account_id: &str, checked: &Checked) {
    use crate::accounts::long_token::usage;
    let limits = checked
        .limits
        .iter()
        .filter_map(|limit| {
            let window = match limit.window.as_str() {
                "5h" => "fiveHour",
                "7d" => "sevenDay",
                "7d_oi" => usage::FABLE,
                _ => return None,
            };
            Some(usage::ChatLimit {
                window: window.to_string(),
                used: limit.used * 100.,
                resets_at: limit.resets_at,
            })
        })
        .collect();
    usage::note_chat(account_id, limits, Utc::now(), usage::Read::Answer);
}

/// Tries a token that was just made, again for a few seconds while Claude can't be reached: the
/// user approved it, and it is gone when it can't be kept.
pub(super) fn check_made(home: &Path, token: &str, cancel: &AtomicBool) -> Result<Checked, String> {
    let mut tries = 1;
    loop {
        match check(home, token) {
            Err(why)
                if why == NOT_CHECKED && tries < MADE_TRIES && !cancel.load(Ordering::SeqCst) =>
            {
                tries += 1;
                std::thread::sleep(MADE_TRY_AGAIN_AFTER);
            }
            Err(why) if why == REFUSED => {
                return Err(NOT_ACCEPTED.to_string());
            }
            checked => return checked,
        }
    }
}

/// Whether Claude still takes the account's saved token. `None` when that can't be told now.
/// BLOCKING.
pub(crate) fn still_works(state: &AppState, account_id: &str) -> Option<bool> {
    let sealed = super::long_token::sealed_token(&state.paths, account_id)?;
    let token = crate::vault::unseal(&state.paths, &sealed).ok()?;
    match check(&state.paths.home_dir, &token) {
        Ok(checked) => {
            note_limits(account_id, &checked);
            Some(true)
        }
        Err(why) if why == REFUSED || why == TOKEN_OVER => Some(false),
        Err(_) => None,
    }
}

/// Asks Claude whose the account's token is, unless that is known. An error is a sentence for the
/// user. BLOCKING.
pub(crate) fn make_sure(
    state: &AppState,
    account_id: &str,
    organization: &str,
) -> Result<(), String> {
    if organization.is_empty() || super::long_token::is_sure(&state.paths, account_id) {
        return Ok(());
    }
    let Some(sealed) = super::long_token::sealed_token(&state.paths, account_id) else {
        return Ok(());
    };
    let token = crate::vault::unseal(&state.paths, &sealed)
        .map_err(|_| "This computer can't open the saved token. Approve this account again.")?;
    match check(&state.paths.home_dir, &token)?.organization {
        Some(told) if told == organization => {
            super::long_token::note_sure(&state.paths, account_id, &sealed)
        }
        Some(_) => Err(
            "This one-year sign-in belongs to another Claude account. Approve this account again."
                .to_string(),
        ),
        // An older Claude Code doesn't tell.
        None => Ok(()),
    }
}

/// Whether Claude says that the token `sealed` belongs to `organization` and still works. `None`
/// when that can't be told now. BLOCKING.
pub(crate) fn belongs(state: &AppState, sealed: &str, organization: &str) -> Option<bool> {
    let token = crate::vault::unseal(&state.paths, sealed).ok()?;
    match check(&state.paths.home_dir, &token) {
        // An older Claude Code doesn't tell whose it is.
        Ok(checked) => Some(
            organization.is_empty() || checked.organization.is_none_or(|told| told == organization),
        ),
        Err(why) if why == REFUSED || why == TOKEN_OVER => Some(false),
        Err(_) => None,
    }
}

/// Sends one short message with the token, the way a chat on it would. An error is a sentence for
/// the user. BLOCKING.
pub(crate) fn check(home: &Path, token: &str) -> Result<Checked, String> {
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
        // Prints the answer's headers, which name the organization and the limits.
        .env("ANTHROPIC_LOG", "debug")
        .env("DISABLE_AUTOUPDATER", "1");
    let limits = RunLimits {
        timeout: CHECK_TIMEOUT,
        stdin: None,
        stdout: Keep::Head(1024 * 1024),
        stderr: Keep::Head(1024 * 1024),
    };
    let output = run_bounded(command, limits).map_err(|_| NOT_CHECKED)?;
    let said = String::from_utf8_lossy(&output.stdout);
    verdict(&said)?;
    let mut checked = headers(&said);
    if checked.organization.is_none() {
        checked = headers(&String::from_utf8_lossy(&output.stderr));
    }
    checked.email = told_email(folder.path());
    Ok(checked)
}

/// Reads the organization and the limits out of the headers in Claude's debug output, which prints
/// them as `"anthropic-organization-id": "…"`.
fn headers(said: &str) -> Checked {
    let value = |name: &str| {
        let after = &said[said.rfind(&format!("\"{name}\""))? + name.len() + 2..];
        let value = after.trim_start().strip_prefix(':')?.trim_start();
        let value = value.strip_prefix('"')?.split('"').next()?;
        (!value.is_empty() && value.len() <= 128).then(|| value.to_string())
    };
    const LIMIT: &str = "anthropic-ratelimit-unified-";
    let mut limits: Vec<CheckedLimit> = Vec::new();
    for part in said.split(&format!("\"{LIMIT}")).skip(1) {
        let Some(window) = part
            .split('"')
            .next()
            .and_then(|name| name.strip_suffix("-utilization"))
        else {
            continue;
        };
        if limits.iter().any(|limit| limit.window == window) {
            continue;
        }
        let Some(used) = value(&format!("{LIMIT}{window}-utilization"))
            .and_then(|used| used.parse::<f64>().ok())
            .filter(|used| used.is_finite() && *used >= 0.)
        else {
            continue;
        };
        limits.push(CheckedLimit {
            window: window.to_string(),
            used,
            resets_at: value(&format!("{LIMIT}{window}-reset"))
                .and_then(|at| DateTime::from_timestamp(at.parse().ok()?, 0)),
        });
    }
    Checked {
        email: None,
        organization: value("anthropic-organization-id"),
        limits,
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
        Some(status @ (401 | 403)) => {
            let said = answer["result"].as_str().unwrap_or_default();
            Err(if said.contains("expired") {
                TOKEN_OVER
            } else if status == 401 || said.contains("revoked") {
                REFUSED
            } else {
                // Such as a network or country Claude doesn't answer, which says nothing about it.
                NOT_CHECKED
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
