//! The account data the Accounts page reads, from gxserver's `AgentAccountsState`
//! (packages/shared/agent-accounts.ts), with the presentation helpers of accounts/presentation.ts (deleted 2026-10-01),
//! shared/account-usage-windows.ts (deleted 2026-10-01), shared/account-display.ts (deleted 2026-10-01) (Hide emails) and
//! shared/reset-countdown.ts (deleted 2026-10-01).
use super::super::super::catalog::{module, settings_catalog};
pub(super) use super::super::super::fields::action_words::running_words;
pub(super) use super::super::super::fields::dates::{date, day_and_time};
use ghostex_i18n::{tr, tr_args, tr_sent_with};
use serde_json::Value;

/// "45m" or "2h 14m", with the app's language's own units.
fn short_time(minutes: i64) -> String {
    let (hours, minutes) = ((minutes / 60).to_string(), (minutes % 60).to_string());
    if hours == "0" {
        tr_args("{count}m", &[("count", &minutes)])
    } else {
        tr_args(
            "{hours}h {minutes}m",
            &[("hours", &hours), ("minutes", &minutes)],
        )
    }
}

/// An age as gxserver writes it ("3 hours", "1 day", "under a minute") in the short form of
/// [`short_time`], which reads the same in every sentence.
fn age_words(age: &str) -> String {
    match age.split_once(' ') {
        Some((count, "minute" | "minutes")) => tr_args("{count}m", &[("count", count)]),
        Some((count, "hour" | "hours")) => tr_args("{count}h", &[("count", count)]),
        Some((count, "day" | "days")) => tr_args("{count}d", &[("count", count)]),
        Some(("under", _)) => tr_args("{count}m", &[("count", "<1")]),
        _ => age.to_string(),
    }
}

/// When a limit starts over, in the app's language.
pub(super) enum Reset {
    Now,
    /// Within a day: "2h 14m".
    In(String),
    /// Later: the local weekday and time, "Thu 9:00".
    At(String),
}

impl Reset {
    pub(super) fn at(rfc3339: &str) -> Option<Self> {
        let reset = chrono::DateTime::parse_from_rfc3339(rfc3339).ok()?;
        let seconds = reset.timestamp() - chrono::Utc::now().timestamp();
        let minutes = seconds / 60;
        Some(if seconds <= 0 {
            Reset::Now
        } else if minutes < 24 * 60 {
            Reset::In(short_time(minutes.max(1)))
        } else {
            Reset::At(day_and_time(reset.with_timezone(&chrono::Local)))
        })
    }
}

/// The providers whose accounts a helper tool keeps, which also have rules for a limit.
pub(crate) const PROVIDERS: [&str; 2] = ["claude", "codex"];

/// The providers whose accounts run chats. Grok Build's stand among them once a second one was
/// added ([`AccountsState::chat_providers`]); until then it only shows its usage.
pub(crate) const CHAT_PROVIDERS: [&str; 3] = ["claude", "codex", "grok"];

/// `provider` as one of [`CHAT_PROVIDERS`].
pub(crate) fn chat_provider(provider: &str) -> Option<&'static str> {
    CHAT_PROVIDERS.into_iter().find(|known| *known == provider)
}

/// The providers Ghostex only shows the usage of (server/src/accounts/usage_only/).
pub(crate) const USAGE_PROVIDERS: [&str; 4] = ["grok", "cursor", "antigravity", "copilot"];

/// `providerLabel`.
pub(crate) fn provider_label(provider: &str) -> &'static str {
    match provider {
        "claude" => "Claude",
        "cursor" => "Cursor",
        "antigravity" => "Antigravity",
        "copilot" => "Copilot",
        "grok" => "Grok Build",
        _ => "Codex",
    }
}

/// `helperLabel`: what keeps the provider's sign-ins.
pub(crate) fn helper_label(provider: &str) -> &'static str {
    match provider {
        "claude" => "Claude Swap",
        // It keeps them itself.
        "grok" => "Grok Build",
        _ => "Codex Swap",
    }
}

/// `HELPER_NAMES[provider].command`.
pub(crate) fn helper_command(provider: &str) -> &'static str {
    if provider == "claude" {
        "cswap"
    } else {
        "xswap"
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// `AccountUsageWindow`.
#[derive(Clone, Debug)]
pub(crate) struct UsageWindow {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) used_percent: f64,
    pub(crate) limit_window_seconds: Option<f64>,
    pub(crate) model: Option<String>,
    pub(crate) resets_at: Option<String>,
}

impl UsageWindow {
    fn from_value(value: &Value) -> Self {
        Self {
            id: text(value, "id"),
            label: text(value, "label"),
            used_percent: value["usedPercent"].as_f64().unwrap_or(0.0),
            limit_window_seconds: value["limitWindowSeconds"].as_f64(),
            model: value
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| !model.is_empty())
                .map(str::to_string),
            resets_at: value
                .get("resetsAt")
                .and_then(Value::as_str)
                .filter(|reset| !reset.is_empty())
                .map(str::to_string),
        }
    }

    pub(super) fn reset(&self) -> Option<Reset> {
        Reset::at(self.resets_at.as_deref()?)
    }

    /// "resets in 2h 14m", "resets Thu 9:00" or "resets now".
    pub(crate) fn reset_text(&self) -> Option<String> {
        Some(match self.reset()? {
            Reset::Now => tr("resets now").to_string(),
            Reset::In(time) => tr_args("resets in {time}", &[("time", &time)]),
            Reset::At(day) => tr_args("resets {day}", &[("day", &day)]),
        })
    }

    /// [`Self::reset_text`] without its words: "2h 14m", "Thu 9:00" or "now".
    pub(crate) fn reset_time(&self) -> Option<String> {
        Some(match self.reset()? {
            Reset::Now => tr("now").to_string(),
            Reset::In(time) | Reset::At(time) => time,
        })
    }

    /// The window's short name: `5h`, `7d`, `Fable`, `<Model> 7d`, or `<n>h` / `<n>d` from its
    /// length, whatever label an older gxserver sent (gxserver's `CDXC:AgentProviders 2026-10-14`
    /// on `duration_label`; Fable stays "Fable" per gx-core's 2026-09-12 decision on
    /// `account_usage_label`).
    pub(crate) fn short_label(&self) -> String {
        if self
            .model
            .as_deref()
            .is_some_and(|model| model.eq_ignore_ascii_case("fable"))
        {
            return "Fable".into();
        }
        let duration = match self.limit_window_seconds {
            Some(seconds) if seconds >= 604_800.0 => Some("7d".to_string()),
            Some(seconds) if seconds > 0.0 && seconds % 86_400.0 == 0.0 => {
                Some(format!("{}d", (seconds / 86_400.0) as i64))
            }
            Some(seconds) if seconds > 0.0 && seconds % 3_600.0 == 0.0 => {
                Some(format!("{}h", (seconds / 3_600.0) as i64))
            }
            _ if self.is_five_hour() => Some("5h".into()),
            _ if self.is_weekly() || self.model.is_some() => Some("7d".into()),
            _ => None,
        };
        match (self.model.as_deref(), duration) {
            (Some(model), Some(duration)) => format!("{model} {duration}"),
            (None, Some(duration)) => duration,
            _ => self.label.clone(),
        }
    }
    fn is_weekly(&self) -> bool {
        self.id == "sevenDay" || self.limit_window_seconds.unwrap_or(0.0) >= 604_800.0
    }

    fn is_five_hour(&self) -> bool {
        self.id == "fiveHour" || self.limit_window_seconds == Some(18_000.0)
    }
}

/// `AgentAccount`.
#[derive(Clone, Debug)]
pub(crate) struct Account {
    pub(crate) raw: Value,
}

impl Account {
    pub(crate) fn id(&self) -> String {
        text(&self.raw, "id")
    }

    pub(crate) fn provider(&self) -> String {
        text(&self.raw, "provider")
    }

    pub(crate) fn selector(&self) -> String {
        text(&self.raw, "selector")
    }

    /// The computer this account was synced from while it isn't signed in here yet (gxserver's
    /// `syncedFrom`, CDXC:SettingsSync 2026-11-07 in gx-core settings_sync/lists.rs).
    pub(crate) fn synced_from(&self) -> Option<String> {
        self.raw
            .get("syncedFrom")
            .and_then(Value::as_str)
            .filter(|from| !from.is_empty())
            .map(str::to_string)
    }

    pub(crate) fn name(&self) -> String {
        let name = text(&self.raw, "name");
        // An older remote gxserver may still send "Antigravity" as the row name; show the signed-in
        // email instead (or a non-duplicate fallback), never "Antigravity" twice.
        if self.provider() == "antigravity"
            && (name.trim().is_empty() || name.trim().eq_ignore_ascii_case("antigravity"))
        {
            let email = self.email();
            if !email.trim().is_empty() {
                return email;
            }
            return "Signed in on this computer".into();
        }
        name
    }

    /// The name as drawn: in Broadcast mode the account's slot ("Account 2"), as the titlebar
    /// names it (`account_display_name`), since a one-word name ("Acme") is no email, key or
    /// registered value the screen mask would catch. Saves and edits keep using `name`.
    pub(crate) fn shown_name(&self) -> String {
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return match self.selector().as_str() {
                "" => "Account".to_string(),
                selector => ghostex_i18n::tr_args("Account {selector}", &[("selector", &selector)]),
            };
        }
        self.name()
    }

    /// The plan as drawn: none in Broadcast mode, where usage and plans are hidden.
    pub(crate) fn shown_plan(&self) -> Option<String> {
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return None;
        }
        self.plan()
    }

    pub(crate) fn email(&self) -> String {
        text(&self.raw, "email")
    }

    pub(crate) fn color(&self) -> String {
        let color = text(&self.raw, "color");
        if color.is_empty() {
            "neutral".into()
        } else {
            color
        }
    }

    pub(crate) fn indicator(&self) -> String {
        text(&self.raw, "indicator")
    }

    pub(crate) fn eligible(&self) -> bool {
        self.raw["eligible"].as_bool() == Some(true)
    }

    /// Manual (rigid): chats on it never move to another account (server/src/accounts/model.rs
    /// `keeps_its_sessions`).
    pub(crate) fn rigid(&self) -> bool {
        !self.eligible() && self.raw["rigid"].as_bool() == Some(true)
    }

    /// The workspaces that picked the account; none means Personal (accounts/membership.rs).
    pub(crate) fn workspace_ids(&self) -> Vec<String> {
        let ids = self.raw["workspaceIds"].as_array().into_iter().flatten();
        ids.filter_map(Value::as_str).map(str::to_owned).collect()
    }

    pub(crate) fn keep_apart(&self) -> bool {
        self.raw["keepApart"].as_bool() == Some(true)
    }

    /// Why gxserver took this login out of automatic switching (server/src/accounts/disabled.rs).
    pub(crate) fn disabled_reason(&self) -> Option<String> {
        self.raw
            .get("disabledReason")
            .and_then(Value::as_str)
            .filter(|reason| !reason.is_empty())
            .map(str::to_string)
    }

    pub(crate) fn registered(&self) -> bool {
        self.raw["registered"].as_bool() == Some(true)
    }

    pub(crate) fn status(&self) -> String {
        text(&self.raw, "status")
    }
    /// The saved login stopped working (or is missing): the account needs Reconnect. An account
    /// the user turned off never does.
    pub(crate) fn needs_sign_in(&self) -> bool {
        !matches!(self.status().as_str(), "ready" | "loading") && !self.user_disabled()
    }
    /// Its sign-in is missing here and the user marked it Not used on this computer, so nothing
    /// asks for it.
    pub(crate) fn not_used_here(&self) -> bool {
        self.needs_sign_in() && self.raw["signInIgnored"] == true
    }
    /// It waits for the user to sign in: it stands in Needs you.
    pub(crate) fn asks_for_sign_in(&self) -> bool {
        self.needs_sign_in() && !self.not_used_here()
    }
    /// The user turned the account off (the Enabled switch; gxserver's `CDXC:AgentProviders
    /// 2026-10-14` on `SavedAccount::user_disabled`).
    pub(crate) fn user_disabled(&self) -> bool {
        self.raw["userDisabled"].as_bool() == Some(true) || self.raw["status"] == "disabled"
    }
    /// The figure the account list shows: the most used of its headline windows.
    pub(crate) fn tightest_percent(&self) -> Option<f64> {
        if self.user_disabled() {
            return None;
        }
        self.headline_windows()
            .iter()
            .map(|window| window.used_percent)
            .fold(None, |most, used| {
                Some(most.map_or(used, |most: f64| most.max(used)))
            })
    }
    /// The windows the detail pane draws as bars: five-hour first, then the others (the headline windows already come in that order).
    pub(crate) fn usage_bars(&self) -> Vec<UsageWindow> {
        let mut windows = self.headline_windows();
        // gxserver already lists a usage-only account's windows in order (Antigravity's 5h, 7d, then
        // each other Antigravity group's 5h and 7d); sorting would pull every group's 5h together.
        if !self.usage_only() {
            windows.sort_by_key(|window| !window.is_five_hour());
        }
        windows
    }

    /// A Cursor, Antigravity or Copilot account, which only shows usage.
    pub(crate) fn usage_only(&self) -> bool {
        self.raw["usageOnly"].as_bool() == Some(true)
    }

    /// The plan the provider reported ("Pro", "Google AI Ultra").
    pub(crate) fn plan(&self) -> Option<String> {
        self.raw
            .get("plan")
            .and_then(Value::as_str)
            .filter(|plan| !plan.is_empty())
            .map(str::to_string)
    }

    /// The labelled values a usage-only account shows under its bars.
    pub(crate) fn details(&self) -> Vec<(String, String)> {
        self.raw["details"]
            .as_array()
            .map(|details| {
                details
                    .iter()
                    .map(|detail| (text(detail, "label"), text(detail, "value")))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn show_in_titlebar(&self) -> bool {
        !self.user_disabled() && self.raw["showInTitlebar"].as_bool() == Some(true)
    }

    /// Why its usage can't be read, in the app's language: gxserver's words, or another program's
    /// as they came.
    pub(crate) fn usage_error(&self) -> Option<String> {
        self.raw
            .get("usageError")
            .and_then(Value::as_str)
            .filter(|error| !error.is_empty())
            .map(|error| {
                tr_sent_with(error, |place, words| match place {
                    "age" => age_words(words),
                    _ => words.to_string(),
                })
            })
    }

    /// The wizard gave the account a one-year sign-in, and nobody signs in here any more
    /// (gxserver's `oneYear`): "Sign-in ends 28 Dec 2027".
    fn signed_in_for_a_year(&self) -> Option<String> {
        let year = &self.raw["oneYear"];
        if !self.goes_without_sign_in() {
            return None;
        }
        let Some(ends) = year["endsAt"]
            .as_str()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        else {
            return Some(tr("One-year sign-in").to_string());
        };
        let day = date(ends.with_timezone(&chrono::Local), "%-d %b %Y");
        Some(tr_args("Sign-in ends {day}", &[("day", &day)]))
    }

    fn goes_without_sign_in(&self) -> bool {
        matches!(
            self.raw["oneYear"]["use"].as_str(),
            Some("now" | "atTheEnd")
        )
    }

    /// The sign-in ended and the account's one-year token took over ("night cover", gxserver's
    /// `longToken.nightCover`): since when, as "27 Dec, 3:12 AM". Its status stays ready meanwhile.
    /// `None` where that is how the account is meant to be signed in.
    pub(crate) fn on_token_since(&self) -> Option<String> {
        if self.goes_without_sign_in() {
            return None;
        }
        let since = self.raw["longToken"]["nightCover"]["since"].as_str()?;
        let since = chrono::DateTime::parse_from_rfc3339(since).ok()?;
        Some(date(since.with_timezone(&chrono::Local), "%-d %b, {time}"))
    }

    /// The sign-in ends within the week (gxserver's `signInEndsSoon`, server/src/accounts/sign_in_ends.rs):
    /// the row offers Sign in again before it does.
    pub(crate) fn sign_in_ends_soon(&self) -> bool {
        self.raw["signInEndsSoon"] == true
            && !self.needs_sign_in()
            && !self.user_disabled()
            && self.on_token_since().is_none()
    }

    /// "Sign-in ends 21 Jan", or "Sign-in ends in 3 days" in its last week. `None` when the day is
    /// not known or a sign-in is needed already.
    pub(crate) fn sign_in_ends(&self) -> Option<String> {
        if self.needs_sign_in() || self.user_disabled() || self.on_token_since().is_some() {
            return None;
        }
        if let Some(year) = self.signed_in_for_a_year() {
            return Some(year);
        }
        let ends = chrono::DateTime::parse_from_rfc3339(self.raw["signInEndsAt"].as_str()?).ok()?;
        if !self.sign_in_ends_soon() {
            let day = date(ends.with_timezone(&chrono::Local), "%-d %b");
            return Some(tr_args("Sign-in ends {day}", &[("day", &day)]));
        }
        Some(
            match (ends.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_days() {
                ..=0 => tr("Sign-in ends within a day").to_string(),
                1 => tr("Sign-in ends in 1 day").to_string(),
                days => tr_args(
                    "Sign-in ends in {count} days",
                    &[("count", &days.to_string())],
                ),
            },
        )
    }

    /// Until when nothing here asks for a sign-in: its own end, or the one-year sign-in's where that
    /// one is used or takes over. `None` when that day is not known or a sign-in is needed already.
    pub(crate) fn signed_in_until(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        if self.needs_sign_in() || self.user_disabled() {
            return None;
        }
        let end = |of: &Value| {
            chrono::DateTime::parse_from_rfc3339(of.as_str()?)
                .ok()
                .map(|at| at.to_utc())
        };
        let normal = end(&self.raw["signInEndsAt"]);
        match self.raw["oneYear"]["use"].as_str() {
            Some("now") => end(&self.raw["oneYear"]["endsAt"]),
            // It starts once the normal one ended, so the later of the two days counts.
            Some("atTheEnd") => end(&self.raw["oneYear"]["endsAt"])
                .map(|year| normal.map_or(year, |at| at.max(year))),
            _ if self.raw["longToken"].is_object() => end(&self.raw["longToken"]["endsAt"]),
            _ => normal,
        }
    }

    /// The one-year sign-in it runs on, or that takes over, ends within the month (gxserver's
    /// `endsSoon`).
    pub(crate) fn year_ends_soon(&self) -> bool {
        let year = if self.goes_without_sign_in() {
            "oneYear"
        } else {
            "longToken"
        };
        self.raw[year]["endsSoon"] == true
    }

    /// How its sign-in stands, on a computer's row: "Signed in until 21 Jan", "Ends in 3 days".
    pub(crate) fn signed_in_words(&self) -> String {
        if self.on_token_since().is_some() {
            return tr("On the one-year sign-in").to_string();
        }
        if self.sign_in_ends_soon()
            && let Some(ends) = self.signed_in_until()
        {
            return match (ends - chrono::Utc::now()).num_days() {
                ..=0 => tr("Ends within a day").to_string(),
                1 => tr("Ends in 1 day").to_string(),
                days => tr_args("Ends in {count} days", &[("count", &days.to_string())]),
            };
        }
        match self.signed_in_until() {
            Some(ends) => tr_args("Signed in until {day}", &[("day", &sign_in_day(ends))]),
            None => tr("Signed in").to_string(),
        }
    }

    /// What the CLI itself said when a read stopped, shown only under Details.
    pub(crate) fn usage_error_detail(&self) -> Option<String> {
        self.raw
            .get("usageErrorDetail")
            .and_then(Value::as_str)
            .filter(|said| !said.is_empty())
            .map(str::to_string)
    }

    pub(crate) fn session_count(&self) -> u64 {
        self.raw["sessionCount"].as_u64().unwrap_or(0)
    }

    pub(crate) fn reset_credits(&self) -> Option<i64> {
        self.raw["resetCredits"].as_i64()
    }

    pub(crate) fn usage(&self) -> Vec<UsageWindow> {
        self.raw["usage"]
            .as_array()
            .map(|windows| windows.iter().map(UsageWindow::from_value).collect())
            .unwrap_or_default()
    }

    /// `selector` as a number for sorting (`Number(a.selector)`).
    pub(crate) fn selector_number(&self) -> f64 {
        // An account waiting for its sign-in here sorts by the number it has on its computer.
        let selector = match self.selector() {
            selector if selector.is_empty() => text(&self.raw, "syncedNumber"),
            selector => selector,
        };
        selector.trim().parse::<f64>().unwrap_or(f64::NAN)
    }

    /// `accountHeadlineWindows`: Claude shows the two tightest of five-hour, weekly and Fable (in
    /// that order, as the usage popup lists them); Codex its five-hour and weekly windows.
    pub(crate) fn headline_windows(&self) -> Vec<UsageWindow> {
        let usage = self.usage();
        if self.usage_only() {
            // Cursor and Copilot have one month window; Antigravity its 5h and 7d, then each other
            // Antigravity group's (Claude/GPT 5h and 7d).
            return usage;
        }
        let main: Vec<&UsageWindow> = usage
            .iter()
            .filter(|window| window.model.is_none())
            .collect();
        let weekly = main
            .iter()
            .find(|window| window.is_weekly())
            .map(|window| (*window).clone());
        let five_hour = main
            .iter()
            .find(|window| window.is_five_hour())
            .map(|window| (*window).clone());
        if self.provider() != "claude" {
            return [five_hour, weekly].into_iter().flatten().collect();
        }
        let scoped: Vec<&UsageWindow> = usage
            .iter()
            .filter(|window| window.model.is_some())
            .collect();
        let fable = scoped
            .iter()
            .find(|window| {
                window
                    .model
                    .as_deref()
                    .is_some_and(|model| model.to_lowercase().contains("fable"))
            })
            .or_else(|| scoped.first())
            .map(|window| (*window).clone());
        let candidates: Vec<UsageWindow> =
            [five_hour, weekly, fable].into_iter().flatten().collect();
        let mut ranked: Vec<(usize, f64)> = candidates
            .iter()
            .enumerate()
            .map(|(index, window)| (index, window.used_percent))
            .collect();
        ranked.sort_by(|left, right| {
            right
                .1
                .partial_cmp(&left.1)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let tightest: Vec<usize> = ranked.into_iter().take(2).map(|(index, _)| index).collect();
        candidates
            .into_iter()
            .enumerate()
            .filter(|(index, _)| tightest.contains(index))
            .map(|(_, window)| window)
            .collect()
    }

    /// `accountFigures`: the two small figures beside the logo, each with its tooltip label.
    ///
    /// CDXC:AgentProviders 2026-09-08 DECISION:
    /// User: Codex account badges show the five-hour percentage on the second line when that limit exists; otherwise show available resets as "2rs" or "0rs". Use the main account windows so Spark's separate five-hour limit does not stand in for an absent account limit. Claude figures are the two tightest of five-hour, weekly, and Fable, five-hour first like the usage popup (see `headline_windows`).
    pub(crate) fn figures(&self) -> [(Option<String>, String); 2] {
        let windows = self.headline_windows();
        let first = windows.first();
        let second = windows.get(1);
        [
            (
                first.map(|window| window.label.clone()),
                first
                    .map(|window| format!("{}%", window.used_percent.round() as i64))
                    .unwrap_or_else(|| "·".into()),
            ),
            match (second, self.provider() == "codex", self.reset_credits()) {
                (Some(window), _, _) => (
                    Some(window.label.clone()),
                    format!("{}%", window.used_percent.round() as i64),
                ),
                (None, true, Some(credits)) => (
                    Some("Available usage resets".into()),
                    format!("{credits}rs"),
                ),
                _ => (None, "·".into()),
            },
        ]
    }
}

/// `AgentAccountsState`.
#[derive(Clone, Debug)]
pub(crate) struct AccountsState {
    pub(crate) raw: Value,
}

impl AccountsState {
    /// The accounts of `machine` among those the sidebar shows (`titlebar_entry` in
    /// titlebar/account_usage.rs), each as gxserver sends it to Accounts too. The ones hidden there
    /// are missing, like everything beside the accounts.
    pub(super) fn in_sidebar(entries: &[Value], machine: &str) -> Self {
        let of = |usage_only: bool| -> Vec<&Value> {
            entries
                .iter()
                .filter(|entry| entry["titlebarMachine"] == machine && entry["hub"] != true)
                .filter(|entry| (entry["usageOnly"] == true) == usage_only)
                .collect()
        };
        Self {
            raw: serde_json::json!({ "accounts": of(false), "usageAccounts": of(true) }),
        }
    }

    /// How many accounts `provider` has with the hidden ones, where the sidebar knows it.
    pub(super) fn count_in_sidebar(&self, provider: &str) -> Option<usize> {
        let account = self.registered(provider).into_iter().next()?;
        let count = account.raw["providerAccountCount"].as_u64()?;
        usize::try_from(count).ok()
    }

    /// Whether this computer has several Grok Build accounts, each of which runs chats.
    fn has_grok_accounts(&self) -> bool {
        self.raw["accounts"]
            .as_array()
            .is_some_and(|accounts| accounts.iter().any(|one| one["provider"] == "grok"))
    }

    /// The providers with a list of their own here.
    pub(crate) fn chat_providers(&self) -> &'static [&'static str] {
        if self.has_grok_accounts() {
            &CHAT_PROVIDERS
        } else {
            &PROVIDERS
        }
    }

    /// The providers whose usage alone is shown here.
    pub(crate) fn usage_providers(&self) -> &'static [&'static str] {
        if self.has_grok_accounts() {
            &USAGE_PROVIDERS[1..]
        } else {
            &USAGE_PROVIDERS
        }
    }

    /// Whether Add account signs in to one more Grok Build account: this computer can keep
    /// several, and has its first.
    pub(crate) fn adds_grok_account(&self) -> bool {
        self.raw["grokAtLimitChoices"].is_array()
            && self
                .accounts()
                .iter()
                .any(|account| account.provider() == "grok")
    }

    /// What a Grok chat can do at its limit; one choice is none.
    pub(crate) fn grok_limit_choices(&self) -> Vec<String> {
        self.raw["grokAtLimitChoices"]
            .as_array()
            .map(|choices| {
                choices
                    .iter()
                    .filter_map(|choice| choice.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The accounts that run chats, then the usage-only ones (`usageAccounts`).
    pub(crate) fn accounts(&self) -> Vec<Account> {
        ["accounts", "usageAccounts"]
            .into_iter()
            .filter_map(|key| self.raw[key].as_array())
            .flatten()
            .map(|raw| Account { raw: raw.clone() })
            .collect()
    }

    /// The saved accounts of `provider`, by slot.
    pub(crate) fn registered(&self, provider: &str) -> Vec<Account> {
        let mut accounts: Vec<Account> = self
            .accounts()
            .into_iter()
            .filter(|account| account.provider() == provider && account.registered())
            .collect();
        accounts.sort_by(|left, right| {
            left.selector_number()
                .partial_cmp(&right.selector_number())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        accounts
    }

    /// The saved accounts of `provider` in the account list's order: the ones in use, then the ones
    /// not used on this computer, then the paused ones, each part by slot. Slots, switching and
    /// rotation still follow `registered`.
    ///
    /// CDXC:Settings 2026-12-28 DECISION:
    /// User, of a paused account: "bring it bottom of it's own part of the list". Paused accounts stay last per agent, as they asked on 2026-11-17 ("group disabled accounts here at the bottom of the list ... per claude and per codex separately"); the ones that need a sign-in are no longer kept between the working ones, they stand in Needs you above every list (rows.rs).
    pub(crate) fn listed(&self, provider: &str) -> Vec<Account> {
        let mut accounts = self.registered(provider);
        accounts.sort_by_key(|account| (account.user_disabled(), account.not_used_here()));
        accounts
    }

    /// `data.helpers.find(h => h.provider === provider)`.
    pub(crate) fn helper(&self, provider: &str) -> Option<Value> {
        self.raw["helpers"]
            .as_array()
            .and_then(|helpers| helpers.iter().find(|helper| helper["provider"] == provider))
            .cloned()
    }

    pub(crate) fn defaults(&self, provider: &str) -> Value {
        let policy = &self.raw["defaults"][provider];
        if policy.is_object() {
            policy.clone()
        } else {
            serde_json::json!({ "enabled": true, "atLimit": "switch", "priority": "soonestReset", "retryErrors": true })
        }
    }

    pub(crate) fn default_account(&self, provider: &str) -> Option<String> {
        self.raw["defaultAccounts"][provider]
            .as_str()
            .map(str::to_string)
    }

    /// `data.newSessionAccounts?.[provider] ?? { rule: 'auto' }`.
    pub(crate) fn new_session_choice(&self, provider: &str) -> Value {
        let choice = &self.raw["newSessionAccounts"][provider];
        if choice.is_object() {
            choice.clone()
        } else {
            serde_json::json!({ "rule": "auto" })
        }
    }
}

/// `NEW_SESSION_ACCOUNT_RULES`.
pub(crate) fn new_session_rules() -> Vec<(String, String)> {
    settings_catalog()
        .module_value(module::AGENT_ACCOUNTS, "NEW_SESSION_ACCOUNT_RULES")
        .and_then(Value::as_array)
        .map(|rules| {
            rules
                .iter()
                .map(|rule| (text(rule, "rule"), text(rule, "label")))
                .collect()
        })
        .unwrap_or_default()
}

/// `POLICY_PRIORITY_OPTIONS`.
pub(crate) const POLICY_PRIORITY_OPTIONS: [(&str, &str); 4] = [
    ("leastUsed", "Lowest usage first"),
    ("mostUsed", "Highest usage first"),
    ("soonestReset", "Earliest reset first"),
    ("latestReset", "Latest reset first"),
];

/// `maskAccountText`: every email-shaped run keeps its first and last address characters.
pub(crate) fn mask_account_text(text: &str) -> String {
    let mut out = String::new();
    let characters: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < characters.len() {
        // Find an `@` whose left and right runs are non-empty and contain no whitespace or `@`.
        if characters[index] == '@' {
            let start = {
                let mut start = index;
                while start > 0
                    && !characters[start - 1].is_whitespace()
                    && characters[start - 1] != '@'
                {
                    start -= 1;
                }
                start
            };
            let end = {
                let mut end = index + 1;
                while end < characters.len()
                    && !characters[end].is_whitespace()
                    && characters[end] != '@'
                {
                    end += 1;
                }
                end
            };
            let local_len = index - start;
            if local_len > 0 && end > index + 1 {
                // The local part was already copied to `out`; replace it.
                for _ in 0..local_len {
                    out.pop();
                }
                let local: Vec<char> = characters[start..index].to_vec();
                out.push(local[0]);
                out.push_str("•••");
                if local.len() > 1 {
                    out.push(*local.last().unwrap_or(&local[0]));
                }
                out.push_str("@•••••.•••");
                index = end;
                continue;
            }
        }
        out.push(characters[index]);
        index += 1;
    }
    out
}

/// `normalizeAccountIndicatorInput`: up to two letters or digits; a lone hyphen hides it.
pub(crate) fn normalize_account_indicator_input(value: &str) -> String {
    if value == "-" {
        return "-".into();
    }
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .take(2)
        .collect()
}

/// `AccountHelperTool`.
#[derive(Clone, Debug)]
pub(crate) struct HelperTool {
    pub(crate) raw: Value,
}

impl HelperTool {
    pub(crate) fn provider(&self) -> String {
        text(&self.raw, "provider")
    }

    pub(crate) fn installed(&self) -> bool {
        self.raw["installed"].as_bool() == Some(true)
    }

    pub(crate) fn path(&self) -> Option<String> {
        self.raw
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
            .map(str::to_string)
    }

    pub(crate) fn version(&self) -> Option<String> {
        self.raw
            .get("version")
            .and_then(Value::as_str)
            .filter(|version| !version.is_empty())
            .map(str::to_string)
    }

    pub(crate) fn latest_version(&self) -> Option<String> {
        self.raw
            .get("latestVersion")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub(crate) fn update_available(&self) -> Option<bool> {
        self.raw["updateAvailable"].as_bool()
    }

    pub(crate) fn check_error(&self) -> Option<String> {
        self.raw
            .get("checkError")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub(crate) fn can(&self, action: &str) -> bool {
        self.raw["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|candidate| candidate == action))
    }

    /// The running job's action, or `None`.
    pub(crate) fn running_action(&self) -> Option<String> {
        let job = &self.raw["job"];
        (job["status"] == "running").then(|| text(job, "action"))
    }

    pub(crate) fn job(&self) -> Option<&Value> {
        self.raw.get("job").filter(|job| job.is_object())
    }

    /// Tooltip for Install: how Ghostex installs the helper.
    pub(crate) fn install_plan(&self) -> Option<String> {
        self.raw
            .get("installPlan")
            .and_then(Value::as_str)
            .filter(|plan| !plan.is_empty())
            .map(str::to_string)
    }

    /// `pendingSwitch.message`: a Windows Claude Swap update, reinstall or uninstall that waits
    /// for the running Claude sessions to close (server/src/accounts/claude_swap_switch.rs).
    pub(crate) fn pending_switch_message(&self) -> Option<String> {
        self.raw["pendingSwitch"]["message"]
            .as_str()
            .filter(|message| !message.is_empty())
            .map(ghostex_i18n::tr_sent)
    }

    pub(crate) fn unavailable_reason(&self) -> Option<String> {
        self.raw
            .get("unavailableReason")
            .and_then(Value::as_str)
            .filter(|reason| !reason.is_empty())
            .map(str::to_string)
    }

    /// `needsSystemTools`: Codex Swap's installer waits only for curl and the certificates, which
    /// Ghostex installs in a terminal (server/src/accounts/helper_tools.rs `tool_view`).
    pub(crate) fn needs_system_tools(&self) -> bool {
        self.raw["needsSystemTools"].as_bool() == Some(true)
    }

    /// The last install's failure while the helper is still missing: its error, then its output.
    pub(crate) fn failed_install(&self) -> Option<(String, String)> {
        let job = self.job()?;
        (!self.installed()
            && self.running_action().is_none()
            && job["status"] == "failed"
            && job["action"] == "install")
            .then(|| (text(job, "error"), text(job, "output")))
    }

    /// `offersInstall`: gxserver can install the missing helper itself (a remote computer on an
    /// older gxserver cannot).
    pub(crate) fn offers_install(&self) -> bool {
        !self.installed()
            && (self.can("install")
                || self.unavailable_reason().is_some()
                || self.running_action().is_some())
    }
}
/// "21 Jan", with its year once it is more than half a year away ("3 Nov 2027").
pub(crate) fn sign_in_day(at: chrono::DateTime<chrono::Utc>) -> String {
    let far = (at - chrono::Utc::now()).num_days() > 180;
    date(
        at.with_timezone(&chrono::Local),
        if far { "%-d %b %Y" } else { "%-d %b" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_one_year_sign_in_that_waits_counts_from_the_later_day() {
        let until = |how: &str, year: Value| {
            Account {
                raw: json!({
                    "status": "ready",
                    "signInEndsAt": "2099-03-20T09:00:00Z",
                    "oneYear": { "use": how, "endsAt": year },
                }),
            }
            .signed_in_until()
            .map(|at| at.format("%Y-%m-%d").to_string())
        };
        let (before, after) = (json!("2099-03-05T09:00:00Z"), json!("2099-12-05T09:00:00Z"));
        assert_eq!(until("atTheEnd", before.clone()).unwrap(), "2099-03-20");
        assert_eq!(until("atTheEnd", after).unwrap(), "2099-12-05");
        assert_eq!(until("now", before).unwrap(), "2099-03-05");
        assert_eq!(until("atTheEnd", Value::Null), None);
    }
}
