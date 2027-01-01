//! Grok Build: the plan usage of the CLI signed in on this computer. Prefer its
//! own plan report. Older builds need a direct billing read with their existing
//! sign-in. Ghostex never renews or saves Grok Build credentials. Since 2026-12-14
//! Add account runs Grok Build's own `grok login` when it is signed out (cli_login.rs,
//! Q1508), which replaces telling the user to run it; the sign-in stays Grok Build's.
//!
//! CDXC:AgentProviders 2026-12-03 DECISION:
//! User: "we need to get usage for cursor account and show it please but from grok build instead
//! check online for a repo to do this ... i still wanna show cursor usage/ grok build usage in the
//! sidebar". Cursor became Grok Build on 2026-11-30. The Cursor meter (cursor.rs) is a Cursor
//! sign-in of Ghostex's own against Cursor's dashboard service; Grok Build signs in to xAI
//! (`auth.x.ai`), a different account system and endpoint, so it can't read through the Cursor
//! meter and gets an entry of its own, named "Grok Build" like the agent. A Cursor plan merged into
//! The X Subscription is one shared pool, which this entry shows. One entry per computer, like
//! Antigravity: it reports whoever Grok Build is signed in as.
//!
//! CDXC:AgentProviders 2026-12-03 WHY:
//! On older builds `grok usage --json` prints the plan's limit only on Grok's daemon route; on the shell route
//! (grok 1.0.103, the Mac on 2026-12-03) it exits 1 with "can't show your plan's usage here yet".
//! Only for that fallback, the read calls the service `/usage` calls: `GET {cli-chat-proxy}/billing?format=credits`
//! (seen in grok 1.0.103's binary and its log line "billing: fetched credits config"). The request,
//! the `auth.json` entry choice (the `https://auth.x.ai::` OIDC scope, then the legacy
//! `https://accounts.x.ai/sign-in`), the answer's fields, the plan names and the team rule follow
//! CodexBar (https://github.com/steipete/CodexBar, MIT, Sources/CodexBarCore/Providers/Grok/:
//! GrokAuth.swift, GrokCreditsProxyFetcher.swift, GrokPlan.swift, GrokWebBillingFetcher.swift and
//! GrokProviderDescriptor.swift). An expired or refused token is never renewed here: renewing
//! would spend Grok Build's refresh token, so the entry asks the user to open Grok Build, which
//! renews it itself.
//! SEE-ALSO: server/src/accounts/usage_only/antigravity.rs (the other CLI signed in on this computer).

mod cli;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::http::{self, agent, answer, Failure};
use super::signin::{Progress, SignedIn};
use super::store::{Credential, UsageAccount};
use super::{Detail, Reading};
use crate::accounts::model::UsageWindow;

const NAME: &str = "Grok Build";
/// Grok Build's own default for `GROK_CLI_CHAT_PROXY_BASE_URL` (its docs, 02-authentication.md).
const PROXY: &str = "https://cli-chat-proxy.grok.com/v1";
/// The `auth.json` scope `grok login` writes for an xAI (SuperGrok) sign-in.
const OIDC_SCOPE: &str = "https://auth.x.ai::";
/// The scope older `grok login` flows wrote.
const LEGACY_SCOPE: &str = "https://accounts.x.ai/sign-in";
/// The one identity of this computer's Grok Build entry: Grok Build's own sign-in, whoever it is.
const IDENTITY: &str = "grok:this-computer";
/// The row title when Grok Build's sign-in names no email.
pub(super) const FALLBACK_NAME: &str = "Signed in on this computer";

const SIGNED_OUT: &str =
    "Grok Build isn't signed in on this computer. Sign it in from Settings > Accounts.";
const EXPIRED: &str = "Grok Build's sign-in on this computer has expired. Open Grok Build so it renews it, then Refresh.";
const TEAM: &str = "This Grok Build sign-in is a team's, which has no personal usage limit.";
const NO_USAGE: &str = "Grok Build didn't report this plan's usage.";

/// Grok Build's folder: `GROK_HOME`, else `~/.grok`. A gxserver started from a Grok chat has that
/// chat's account folder there, which is not the computer's own.
pub(crate) fn grok_home() -> PathBuf {
    std::env::var_os("GROK_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .filter(|home| !crate::accounts::grok_homes::is_added(home))
        .unwrap_or_else(|| crate::resume_lookup::home_dir().join(".grok"))
}

/// The billing service's base: Grok Build's own proxy override when the user set one.
fn proxy() -> String {
    std::env::var("GROK_CLI_CHAT_PROXY_BASE_URL")
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| base.starts_with("https://") || base.starts_with("http://127.0.0.1"))
        .unwrap_or_else(|| PROXY.to_string())
}

/// What a read takes from Grok Build's sign-in. The token lives only for the read.
struct Login {
    token: String,
    email: String,
    name: String,
    /// `principal_type: "team"`: a team's sign-in rather than a person's (CodexBar's GrokAuth).
    team: bool,
}

/// Grok Build's current sign-in from the main folder's `auth.json`, never kept or written back.
fn login() -> Result<Login, Failure> {
    login_in(&grok_home())
}

/// The entry of `folder`'s `auth.json` that holds Grok Build's sign-in.
fn entry_in(folder: &Path) -> Result<Value, Failure> {
    let text = match std::fs::read_to_string(folder.join("auth.json")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(Failure::NeedsSignIn(SIGNED_OUT.into()))
        }
        Err(_) => {
            return Err(Failure::Unavailable(
                "Ghostex couldn't read Grok Build's sign-in on this computer.".into(),
            ))
        }
    };
    let root: Map<String, Value> = serde_json::from_str(&text).map_err(|_| {
        Failure::Unavailable("Grok Build's sign-in file on this computer can't be read.".into())
    })?;
    // Only an entry that holds a token counts: a partial OIDC record must not hide a good legacy one.
    let mut oidc = None;
    let mut legacy = None;
    for (scope, entry) in &root {
        if entry["key"]
            .as_str()
            .is_none_or(|key| key.trim().is_empty())
        {
            continue;
        }
        if scope.starts_with(OIDC_SCOPE) {
            oidc = Some(entry);
        } else if scope == LEGACY_SCOPE || scope.contains("/sign-in") {
            legacy = Some(entry);
        }
    }
    oidc.or(legacy)
        .cloned()
        .ok_or_else(|| Failure::NeedsSignIn(SIGNED_OUT.into()))
}

fn login_in(folder: &Path) -> Result<Login, Failure> {
    let entry = entry_in(folder)?;
    let key = entry["key"].as_str().unwrap_or_default();
    let expired = entry["expires_at"]
        .as_str()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| at.timestamp_millis() <= http::now_ms());
    if expired {
        return Err(Failure::NeedsSignIn(EXPIRED.into()));
    }
    let person = person_of(&entry);
    Ok(Login {
        token: key.trim().to_string(),
        email: person.email,
        name: person.name,
        team: person.team,
    })
}

/// Who a Grok folder is signed in as, without the token.
pub(crate) struct Person {
    /// xAI's own id of the person; empty in sign-ins of older Grok Builds.
    pub user_id: String,
    pub email: String,
    pub name: String,
    pub team: bool,
}

fn person_of(entry: &Value) -> Person {
    let text = |field: &str| entry[field].as_str().unwrap_or_default().trim().to_string();
    Person {
        user_id: text("user_id"),
        email: text("email"),
        name: [text("first_name"), text("last_name")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        team: text("principal_type").eq_ignore_ascii_case("team"),
    }
}

/// Who `folder` is signed in as; also when its token ran out, which Grok Build renews itself.
pub(crate) fn person_in(folder: &Path) -> Option<Person> {
    entry_in(folder).ok().map(|entry| person_of(&entry))
}

/// The plan usage of the account signed in in `folder` (accounts/grok_homes.rs).
pub(crate) struct FolderUsage {
    pub signed_out: bool,
    pub usage: Vec<UsageWindow>,
    pub error: Option<String>,
}

/// Reads `folder`'s plan usage the way the "Grok Build" entry is read: Grok Build's own report,
/// else the billing service. A token that ran out is not a sign-out: Grok Build is asked for its
/// models, which renews the token in its own folder, and the read is tried once more.
pub(crate) fn read_folder(folder: &Path) -> FolderUsage {
    let read = || match cli::read(Some(folder))? {
        Some(reading) => Ok(reading),
        None => read_with(&login_in(folder)?),
    };
    let mut result = read();
    if matches!(&result, Err(Failure::NeedsSignIn(why)) if why == EXPIRED) {
        match cli::signed_in(folder) {
            Some(true) => result = read(),
            Some(false) => result = Err(Failure::NeedsSignIn(SIGNED_OUT.into())),
            None => {}
        }
    }
    match result {
        Ok(reading) => FolderUsage {
            signed_out: false,
            usage: reading.usage,
            error: None,
        },
        Err(Failure::NeedsSignIn(why)) if why != EXPIRED => FolderUsage {
            signed_out: true,
            usage: Vec::new(),
            error: Some("Grok Build is signed out of this account. Sign in again.".into()),
        },
        Err(Failure::NeedsSignIn(_)) => FolderUsage {
            signed_out: false,
            usage: Vec::new(),
            error: Some("This account's usage shows again once a Grok chat runs on it.".into()),
        },
        Err(failure) => FolderUsage {
            signed_out: false,
            usage: Vec::new(),
            error: Some(failure.message()),
        },
    }
}

fn get(path: &str, token: &str) -> Result<http::Answer, Failure> {
    answer(
        agent()
            .get(&format!("{}{path}", proxy()))
            .header("Authorization", &format!("Bearer {token}"))
            .header("X-XAI-Token-Auth", "xai-grok-cli")
            .header("Accept", "application/json")
            .call(),
        NAME,
    )
}

/// Adds this computer's Grok Build entry: nothing to sign in to, only a first read that proves
/// Grok Build is signed in and its plan reports usage.
pub(super) fn sign_in(progress: &Progress) -> Result<(SignedIn, Reading), Failure> {
    progress.saving();
    let plan = read_plan()?;
    // A slow report can finish after Cancel or a second attempt in this window.
    if progress.wait(std::time::Duration::ZERO) {
        return Err(Failure::Unavailable("Sign-in cancelled.".into()));
    }
    Ok(plan)
}

fn read_plan() -> Result<(SignedIn, Reading), Failure> {
    let home = grok_home();
    let before = crate::accounts::grok_homes::identity_in(&home);
    let (reading, email, name) = if let Some(reading) = cli::read(None)? {
        // The plan report identifies no user. Do not attach a possibly unrelated
        // email from an older install to the CLI's current quota.
        (reading, String::new(), String::new())
    } else {
        let login = login()?;
        (read_with(&login)?, login.email, login.name)
    };
    let after = crate::accounts::grok_homes::identity_in(&home);
    if before != after {
        return Err(Failure::Unavailable(
            "Grok Build's sign-in changed while reading usage. Try Refresh again.".into(),
        ));
    }
    Ok((
        SignedIn {
            identity: IDENTITY.to_string(),
            name: display_name(&email, &name),
            email,
            credential: Credential::default(),
        },
        reading,
    ))
}

/// Who Grok Build is signed in as on this computer: its sign-in's email, else its name. The token
/// that comes with them is dropped unread.
pub(super) fn who() -> Option<String> {
    let login = login().ok()?;
    let shown = display_name(&login.email, &login.name);
    (shown != FALLBACK_NAME).then_some(shown)
}

/// The entry's row title: the email Grok Build's sign-in names, else its name.
pub(crate) fn display_name(email: &str, name: &str) -> String {
    [email.trim(), name.trim()]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or(FALLBACK_NAME)
        .to_string()
}

fn follows_login(account: &UsageAccount) -> bool {
    let name = account.name.trim();
    name.is_empty()
        || name.eq_ignore_ascii_case(FALLBACK_NAME)
        || name.eq_ignore_ascii_case(account.email.trim())
}

/// The entry belongs to this computer. A unified reading has no verified email,
/// so retire the old email and its automatic label together. Keep a custom name.
pub(super) fn sync_identity(account: &mut UsageAccount, name: &str, email: &str) {
    if follows_login(account) {
        account.name = name.to_owned();
    }
    account.email = email.to_owned();
}

pub(crate) fn read(
    account: &UsageAccount,
) -> Result<(Reading, Option<Credential>, Option<(String, String)>), Failure> {
    let (current, reading) = read_plan()?;
    let updated_identity = (account.email != current.email
        || (follows_login(account) && account.name != current.name))
        .then_some((current.name, current.email));
    Ok((reading, None, updated_identity))
}

fn read_with(login: &Login) -> Result<Reading, Failure> {
    let billing = get("/billing?format=credits", &login.token)?;
    if billing.refused() {
        return Err(Failure::NeedsSignIn(EXPIRED.into()));
    }
    if !billing.ok() {
        // A team's sign-in has no personal credits: xAI refuses with "no personal team"
        // (CodexBar's GrokWebBillingFetcher.isTeamBillingUnavailable).
        let no_personal_team = ["error", "message"].iter().any(|field| {
            billing.body[*field].as_str().is_some_and(|text| {
                let text = text.trim().to_ascii_lowercase();
                text == "no personal team" || text == "no personal team."
            })
        });
        if login.team && no_personal_team {
            return Err(Failure::Unavailable(TEAM.into()));
        }
        return Err(billing.unavailable(NAME));
    }
    let tier = billing.body["config"]["subscriptionTier"]
        .as_str()
        .or_else(|| billing.body["subscriptionTier"].as_str())
        .map(str::to_string)
        .or_else(|| {
            // The billed tier, when the billing answer names none (CodexBar's GrokSettingsReader).
            get("/settings", &login.token)
                .ok()
                .filter(|reply| reply.ok())
                .and_then(|reply| {
                    reply.body["subscription_tier_display"]
                        .as_str()
                        .map(str::to_string)
                })
        });
    map(&billing.body, tier.as_deref())
}

/// `SUPERGROK_HEAVY`, `SuperGrok Heavy` and `supergrok-heavy` all read "SuperGrok Heavy".
fn plan_name(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let compact: String = raw
        .chars()
        .filter(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase();
    match compact.as_str() {
        "" => None,
        "supergrokheavy" | "heavy" => Some("SuperGrok Heavy".into()),
        "supergrok" => Some("SuperGrok".into()),
        _ => Some(raw.to_string()),
    }
}

/// Dollars from the service's `{ "val": <cents> }` amounts.
fn cents(amount: &Value) -> Option<f64> {
    if amount.as_object().is_some_and(Map::is_empty) {
        // proto3 JSON leaves out a zero `val`: an empty amount is $0.
        return Some(0.0);
    }
    http::number(&amount["val"]).filter(|cents| *cents >= 0.0)
}

fn dollars(cents: f64) -> String {
    format!("${:.2}", cents / 100.0)
}

fn instant(value: &Value) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?.trim()).ok()
}

/// CDXC:AgentProviders 2026-12-03 DECISION:
/// Grok Build's plan is one shared credit pool per period (`currentPeriod`, weekly for SuperGrok),
/// so it gets one window: `7d` like Claude's and Antigravity's weekly limit, or `Mo` like Cursor's
/// when the period is a month, resetting at the period's end. Pay-as-you-go spend and the prepaid
/// balance are details under it, as Cursor's extra usage is.
fn map(body: &Value, tier: Option<&str>) -> Result<Reading, Failure> {
    let config = &body["config"];
    if !config.is_object() {
        return Err(Failure::Unavailable(NO_USAGE.into()));
    }
    let period = &config["currentPeriod"];
    // The start matches the chosen end, so two different periods are never mixed (CodexBar).
    let (start, end) = match instant(&period["end"]) {
        Some(end) => (instant(&period["start"]), Some(end)),
        None => (
            instant(&config["billingPeriodStart"]),
            instant(&config["billingPeriodEnd"]),
        ),
    };
    let on_demand_cap = cents(&config["onDemandCap"]).filter(|cap| *cap > 0.0);
    let on_demand_used = cents(&config["onDemandUsed"]);
    let now = chrono::Utc::now();
    let active_period = instant(&period["start"])
        .zip(instant(&period["end"]))
        .is_some_and(|(start, end)| start <= now && now < end);
    let percent = match http::number(&config["creditUsagePercent"]).filter(|p| p.is_finite()) {
        Some(percent) => Some(percent),
        None => match on_demand_cap.zip(on_demand_used) {
            Some((cap, used)) => Some(used / cap * 100.0),
            // proto3 JSON leaves out a zero, so a missing percent inside the current period
            // reads 0% used (CodexBar's implicit zero, which it allows only for an active period).
            None => active_period.then_some(0.0),
        },
    };
    let seconds = start
        .zip(end)
        .map(|(start, end)| (end - start).num_seconds())
        .filter(|seconds| *seconds > 0);
    let monthly = period["type"].as_str() == Some("USAGE_PERIOD_TYPE_MONTHLY")
        || seconds.is_some_and(|seconds| seconds > 8 * 86_400);
    let mut windows = Vec::new();
    if let Some(percent) = percent {
        windows.push(UsageWindow {
            id: if monthly { "month" } else { "sevenDay" }.into(),
            label: if monthly { "Mo" } else { "7d" }.into(),
            used_percent: http::clamp_percent(percent),
            limit_window_seconds: (!monthly).then_some(7 * 86_400),
            resets_at: end.map(|end| end.with_timezone(&chrono::Utc).to_rfc3339()),
            model: None,
        });
    }
    let mut details = Vec::new();
    if let Some(cap) = on_demand_cap {
        details.push(Detail::new(
            "Pay as you go",
            format!(
                "{} of {}",
                dollars(on_demand_used.unwrap_or(0.0)),
                dollars(cap)
            ),
        ));
    }
    if let Some(balance) = cents(&config["prepaidBalance"]).filter(|balance| *balance > 0.0) {
        details.push(Detail::new("Prepaid balance", dollars(balance)));
    }
    if windows.is_empty() && details.is_empty() {
        return Err(Failure::Unavailable(NO_USAGE.into()));
    }
    Ok(Reading {
        usage: windows,
        plan: tier.and_then(plan_name),
        details,
    })
}
