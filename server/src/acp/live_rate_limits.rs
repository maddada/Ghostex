//! Live usage limits from a Native agent's own events, handed to gxserver as they arrive.
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! The usage meters (sidebar, titlebar, the chat's 5h/7d rows) only moved when Ghostex polled the providers' usage endpoints, every couple of minutes at best and not at all while those answered 429, and a Native chat on a login Ghostex keeps no account for showed no limits at all: the terminal statusline that feeds a Terminal chat does not run in stream-json or app-server mode. Claude Code emits `rate_limit_event` (`unifiedWindows`: every limit with `utilization` from 0 to 1 and `resetsAt` in epoch seconds; before that field, one window per frame: `rateLimitType`, `utilization`, `resetsAt`; frames repeat only when a value changes) and Codex's app-server emits `account/rateLimits/updated` (a sparse snapshot: `primary`/`secondary` with `usedPercent`, `windowDurationMins` and `resetsAt`) during a turn. The drivers pass each frame here; it is turned into one provider-neutral reading and posted on the chat channel (`action: "rateLimits"`, `accounts/live_usage.rs`), off the reader thread. Polling stays as it was and remains the fallback for everything a frame does not carry. Read are Claude's five_hour, seven_day and seven_day_overage_included (Fable's week, `7d_oi` in the answer's headers), and Codex's own `codex` limit: other models' weekly windows are not in the frames.
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! Every reading carries the account id of the login this host actually started (`accountId`), a per-host id (`hostId`) and when the frame arrived (`observedAtMs`). Looking up the session's account on gxserver cached the pre-switch account across an in-place move (and could misattribute a late frame from the old host or an early frame before `restart::finish` saved the new `accountId`), filing the new account's low usage under the full account it had just left. Readings that cannot be tied to a concrete account send `accountId: null` and never update any saved account.
//! SEE-ALSO: server/src/accounts/live_usage.rs (where readings land), server/src/session_chat_options/detection.rs (the chat meter of a Native session).

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use super::host::{now_ms, GxserverEndpoint};
use super::spec::AcpLaunchProfile;
use crate::accounts::model::Provider;

static SENDER: OnceLock<Mutex<mpsc::Sender<Value>>> = OnceLock::new();

fn expand_tilde(raw: &str, home: &Path) -> PathBuf {
    if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    }
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Resolves the exact Ghostex account id (`claude-<sha256>` / `codex-<sha256>`) of the login this
/// `acp-host` process is launching, or `None` when it runs on a hub, custom agent, API key, or
/// when its login cannot be tied cleanly to an account.
pub(super) fn resolve_launched_account_id(
    family: &str,
    profile: &AcpLaunchProfile,
    home: &Path,
) -> Option<String> {
    if profile.hub_id.is_some() || profile.custom_agent.is_some() {
        return None;
    }
    if !crate::agent_data_access::sign_ins_allowed() {
        return None;
    }
    match family {
        "claude" => resolve_claude_account_id(profile, home),
        "codex" => resolve_codex_account_id(profile, home),
        _ => None,
    }
}

fn resolve_claude_account_id(profile: &AcpLaunchProfile, home: &Path) -> Option<String> {
    if env_nonempty("ANTHROPIC_API_KEY").is_some() {
        return None;
    }
    if let Some(wrapper) = profile.account_wrapper.as_ref() {
        let slot = crate::accounts::claude_resets::ClaudeSlot::read(home, &wrapper.slot).ok()?;
        let session_dir = PathBuf::from(slot.session_dir());
        // If the slot's profile already holds a `.claude.json`, confirm it names this slot's login.
        if session_dir.join(".claude.json").is_file() {
            let live = crate::accounts::session_identity::login_identity(
                Provider::Claude,
                &session_dir,
                home,
            )?;
            if !live.eq_ignore_ascii_case(&slot.identity()) {
                return None;
            }
        }
        return Some(crate::accounts::endpoint::id_of(
            Provider::Claude,
            &slot.identity(),
        ));
    }
    let dir = profile
        .claude_config_dir
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| expand_tilde(value, home))
        .or_else(|| env_nonempty("CLAUDE_CONFIG_DIR").map(|value| expand_tilde(&value, home)))
        .unwrap_or_else(|| ghostex_paths::agent_homes::claude_default_home(home));
    let identity = crate::accounts::session_identity::login_identity(Provider::Claude, &dir, home)?;
    Some(crate::accounts::endpoint::id_of(
        Provider::Claude,
        &identity,
    ))
}

fn resolve_codex_account_id(profile: &AcpLaunchProfile, home: &Path) -> Option<String> {
    if env_nonempty("OPENAI_API_KEY").is_some() {
        return None;
    }
    if let Some(wrapper) = profile.account_wrapper.as_ref() {
        let root = crate::accounts::launch::xswap_root(home);
        let raw = std::fs::read(root.join("accounts.json")).ok()?;
        let data: Value = serde_json::from_slice(&raw).ok()?;
        let row = data["accounts"].as_array()?.iter().find(|row| {
            row["number"].as_u64().map(|n| n.to_string()).as_deref() == Some(wrapper.slot.as_str())
        })?;
        let expected = crate::accounts::codex_identity::codex_identity(
            row.pointer("/identity/accountId")
                .and_then(Value::as_str)
                .unwrap_or(""),
            row.pointer("/identity/userId").and_then(Value::as_str),
        );
        let slot_home = row["home"]
            .as_str()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| root.join("accounts").join(&wrapper.slot));
        let identity = if slot_home.join("auth.json").is_file() {
            let actual = crate::accounts::session_identity::codex_login_identity(&slot_home, home)?;
            if !expected.is_empty()
                && !crate::accounts::codex_identity::identity_matches(
                    Provider::Codex,
                    &expected,
                    &actual,
                )
            {
                return None;
            }
            if actual.contains(':') || expected.is_empty() {
                actual
            } else {
                expected
            }
        } else {
            expected
        };
        return (!identity.is_empty())
            .then(|| crate::accounts::endpoint::id_of(Provider::Codex, &identity));
    }
    let dir = env_nonempty("CODEX_HOME")
        .map(|value| expand_tilde(&value, home))
        .unwrap_or_else(|| ghostex_paths::agent_homes::codex_default_home(home));
    let identity = crate::accounts::session_identity::codex_login_identity(&dir, home)?;
    Some(crate::accounts::endpoint::id_of(Provider::Codex, &identity))
}

/// Remembers this host's gxserver endpoint (one session per `acp-host` process) and the exact
/// account id this host runs on, and starts the thread that posts readings so a driver's stream
/// reader never waits on HTTP.
pub(super) fn install(endpoint: &GxserverEndpoint, account_id: Option<String>) {
    let endpoint = endpoint.clone();
    let host_id = uuid::Uuid::new_v4().to_string();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Value>();
        thread::spawn(move || {
            while let Ok(reading) = rx.recv() {
                let mut params = reading;
                params["action"] = json!("rateLimits");
                params["sessionRef"] = json!(endpoint.session_ref);
                params["hostId"] = json!(host_id);
                params["accountId"] = match &account_id {
                    Some(id) => json!(id),
                    None => Value::Null,
                };
                if let Some(secret) = endpoint.channel_secret.as_deref() {
                    params["channelSecret"] = json!(secret);
                }
                let body = json!({
                    "requestId": format!("acp-rate-limits-{}", now_ms()),
                    "params": params,
                });
                // A gxserver older than this action answers 400; the reading is dropped and the
                // meters keep their polled values.
                let _ = endpoint.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
            }
        });
        Mutex::new(tx)
    });
}

fn send(mut reading: Value) {
    reading["observedAtMs"] = json!(now_ms());
    if let Some(tx) = SENDER.get() {
        let _ = tx.lock().unwrap_or_else(|p| p.into_inner()).send(reading);
    }
}

/// A Claude Code `rate_limit_event` frame.
pub(super) fn claude_event(msg: &Value) {
    if let Some(reading) = claude_reading(msg) {
        send(reading);
    }
}

/// A Codex app-server `account/rateLimits/updated` notification's params.
pub(super) fn codex_notification(params: &Value) {
    if let Some(reading) = codex_reading(params) {
        send(reading);
    }
}

fn finite_number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn epoch_seconds(value: Option<&Value>) -> Option<i64> {
    finite_number(value)
        .filter(|n| *n > 0.0)
        .map(|n| n.round() as i64)
}

fn claude_reading(msg: &Value) -> Option<Value> {
    let info = msg.get("rate_limit_info")?;
    // Seen in 2.1.358: every limit at once, and no `utilization` beside `rateLimitType` any more.
    let windows: Vec<Value> = [
        ("five_hour", "fiveHour", 300),
        ("seven_day", "sevenDay", 10_080),
        ("seven_day_overage_included", "fable", 10_080),
    ]
    .into_iter()
    .filter_map(|(key, id, minutes)| {
        claude_window(id, minutes, info.get("unifiedWindows")?.get(key)?)
    })
    .collect();
    if !windows.is_empty() {
        return Some(json!({ "family": "claude", "windows": windows }));
    }
    let (id, minutes) = match info.get("rateLimitType").and_then(Value::as_str)? {
        "five_hour" => ("fiveHour", 300),
        "seven_day" => ("sevenDay", 10_080),
        _ => return None,
    };
    // An API-key login reports only `status`; there is no window to show.
    Some(json!({ "family": "claude", "windows": [claude_window(id, minutes, info)?] }))
}

fn claude_window(id: &str, minutes: i64, window: &Value) -> Option<Value> {
    // A fraction from 0 to 1; to a tenth of a percent, so 0.55 reads 55, not 55.00000000000001.
    let used = (finite_number(window.get("utilization"))? * 1000.0).round() / 10.0;
    Some(json!({
        "id": id,
        "usedPercent": used.clamp(0.0, 100.0),
        "windowMinutes": minutes,
        "resetsAt": epoch_seconds(window.get("resetsAt")),
    }))
}

fn codex_reading(params: &Value) -> Option<Value> {
    let snapshot = params.get("rateLimits")?;
    // A model's own limit (`limitId` other than `codex`) is not the account's main allowance.
    if snapshot
        .get("limitId")
        .and_then(Value::as_str)
        .is_some_and(|id| id != "codex")
    {
        return None;
    }
    let windows: Vec<Value> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|id| {
            let window = snapshot.get(id)?;
            let used = finite_number(window.get("usedPercent"))?;
            Some(json!({
                "id": id,
                "usedPercent": used.clamp(0.0, 100.0),
                "windowMinutes": window
                    .get("windowDurationMins")
                    .and_then(Value::as_i64)
                    .filter(|m| *m > 0),
                "resetsAt": epoch_seconds(window.get("resetsAt")),
            }))
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    Some(json!({
        "family": "codex",
        "windows": windows,
        "plan": snapshot.get("planType").and_then(Value::as_str),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::spec::AcpAccountWrapper;

    #[test]
    fn hub_and_custom_agent_launches_never_attribute_to_a_saved_account() {
        let dir = tempfile::tempdir().unwrap();
        let hub = AcpLaunchProfile {
            hub_id: Some("hub-1".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_launched_account_id("claude", &hub, dir.path()),
            None
        );
        assert_eq!(resolve_launched_account_id("codex", &hub, dir.path()), None);
        let custom = AcpLaunchProfile {
            custom_agent: Some("custom-1".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_launched_account_id("claude", &custom, dir.path()),
            None
        );
    }

    #[test]
    fn claude_wrapper_resolves_slot_identity_and_rejects_mismatched_session_profile() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let swap = crate::accounts::claude_resets::swap_root(home);
        std::fs::create_dir_all(&swap).unwrap();
        std::fs::write(
            swap.join("sequence.json"),
            json!({
                "activeAccountNumber": 5,
                "accounts": {
                    "1": {"email": "one@example.test", "organizationUuid": "org-1"},
                    "5": {"email": "five@example.test", "organizationUuid": "org-5"}
                }
            })
            .to_string(),
        )
        .unwrap();
        let profile = AcpLaunchProfile {
            account_wrapper: Some(AcpAccountWrapper {
                require_session: false,
                bin: "cswap".into(),
                slot: "5".into(),
            }),
            ..Default::default()
        };
        let expected =
            crate::accounts::endpoint::id_of(Provider::Claude, "five@example.test:org-5");
        assert_eq!(
            resolve_launched_account_id("claude", &profile, home),
            Some(expected)
        );
        // If the slot's session profile holds a different account, refuse to attribute.
        let slot = crate::accounts::claude_resets::ClaudeSlot::read(home, "5").unwrap();
        let sdir = PathBuf::from(slot.session_dir());
        std::fs::create_dir_all(&sdir).unwrap();
        std::fs::write(
            sdir.join(".claude.json"),
            json!({"oauthAccount": {"emailAddress": "one@example.test", "organizationUuid": "org-1"}})
                .to_string(),
        )
        .unwrap();
        assert_eq!(resolve_launched_account_id("claude", &profile, home), None);
    }
}
