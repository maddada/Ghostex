//! Whether a saved limit reset helps with what an account has run out of: the one rule behind every
//! place that shows, offers or suggests a reset.
//!
//! CDXC:AgentProviders 2026-12-31 DECISION:
//! User, of the reset mark on a Claude tile at 100% of its week whose two resets only cover Fable, at 0%: "it's bad because i didn't run out of fable and this resets are only for fable ... we show that reset thing when relevant to what's actuall ran out from my usage". A reset helps when it clears a limit that has run out and leaves no used-up week of the whole account in the way (a Fable reset gives a full account no room). Which limits it clears is what Anthropic reports for the grant (`clears`), never its name; a Claude reset that doesn't say is not taken to help. A Codex reset clears the account's limits. Supersedes, for the tile's arrow, "or a saved reset expires within two days" of 2026-12-27 (Q2390): the Inbox question says that.
//! SEE-ALSO: server/src/accounts/claude_resets.rs (where `clears` and `scope` are read), server/src/accounts/autopilot_reset.rs (`frees`, stricter: what may be spent without the user).

use serde_json::Value;

/// One of an account's usage limits.
#[derive(Clone, Copy, Debug)]
pub struct Limit<'a> {
    /// gxserver's window id: `fiveHour`, `sevenDay`, ...
    pub id: &'a str,
    /// The model it is limited to ("Fable").
    pub model: Option<&'a str>,
    pub used_percent: f64,
    /// It comes back within the day (the 5-hour one).
    pub short: bool,
}

impl Limit<'_> {
    /// It has run out. Extra usage is not a limit a reset is about.
    fn is_out(&self) -> bool {
        self.id != "spend" && self.used_percent >= 100.0
    }
}

/// What a reset does for the account right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetFit {
    /// It clears a limit that has run out, and there is room after it.
    Helps,
    /// It would not give back what ran out, or nothing ran out.
    NotNow,
    /// The computer doesn't say which limits it clears.
    Unknown,
}

/// The model whose own weekly limit Anthropic's `name` is: `seven_day_overage_included` is Fable's,
/// `seven_day_<model>` another model's. `None` for a limit of the whole account or an unknown name.
pub fn model_of_limit(name: &str) -> Option<String> {
    if name == "seven_day_overage_included" {
        return Some("Fable".to_string());
    }
    name.strip_prefix("seven_day_")
        .filter(|model| !model.is_empty() && model.bytes().all(|b| b.is_ascii_lowercase()))
        .map(|model| model[..1].to_ascii_uppercase() + &model[1..])
}

/// Whether Anthropic's `name` is this limit.
pub fn names_limit(name: &str, id: &str, model: Option<&str>) -> bool {
    match (model_of_limit(name), model) {
        (Some(named), Some(model)) => named.eq_ignore_ascii_case(model),
        (None, None) => matches!(
            (name, id),
            ("five_hour", "fiveHour") | ("seven_day", "sevenDay")
        ),
        _ => false,
    }
}

/// `clears`: the limits the reset clears in Anthropic's names, when its computer says.
pub fn reset_fit(provider: &str, clears: Option<&[&str]>, limits: &[Limit<'_>]) -> ResetFit {
    let clears = clears.filter(|names| !names.is_empty());
    if provider != "codex" && clears.is_none() {
        return ResetFit::Unknown;
    }
    let cleared = |limit: &Limit<'_>| match clears {
        Some(names) => names
            .iter()
            .any(|name| names_limit(name, limit.id, limit.model)),
        None => limit.model.is_none(),
    };
    let mut helps = false;
    for limit in limits.iter().filter(|limit| limit.is_out()) {
        if cleared(limit) {
            helps = true;
        } else if limit.model.is_none() && !limit.short {
            return ResetFit::NotNow;
        }
    }
    if helps {
        ResetFit::Helps
    } else {
        ResetFit::NotNow
    }
}

/// Whether to bring up a reset nobody asked about (an expiring one, one to choose at a limit). One
/// for a single model waits until that model's limit has run out.
pub fn worth_suggesting(scope: Option<&str>, fit: ResetFit) -> bool {
    scope.is_none() || fit == ResetFit::Helps
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// The limits of an account as `/api/agentAccounts` sends it.
fn limits(account: &Value) -> Vec<Limit<'_>> {
    list(account, "usage")
        .iter()
        .map(|window| Limit {
            id: text(window, "id").unwrap_or_default(),
            model: text(window, "model"),
            used_percent: window["usedPercent"].as_f64().unwrap_or(0.0),
            short: text(window, "id") == Some("fiveHour")
                || window["limitWindowSeconds"]
                    .as_f64()
                    .is_some_and(|seconds| seconds > 0.0 && seconds <= 86_400.0),
        })
        .collect()
}

/// The model a reset is limited to, as gxserver labels it; `None` for one that covers all usage.
pub fn scope(credit: &Value) -> Option<&str> {
    text(credit, "scope")
}

/// What `credit`, one of the account's `resetCreditDetails`, does for the account now.
pub fn fit_of(account: &Value, credit: &Value) -> ResetFit {
    let clears: Option<Vec<&str>> = credit["clears"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect());
    reset_fit(
        text(account, "provider").unwrap_or_default(),
        clears.as_deref(),
        &limits(account),
    )
}

/// Whether `credit` clears this limit of the account; `None` when its computer doesn't say. A Codex
/// reset clears them all.
pub fn clears_limit(
    account: &Value,
    credit: &Value,
    id: &str,
    model: Option<&str>,
) -> Option<bool> {
    match credit["clears"].as_array() {
        Some(names) => Some(
            names
                .iter()
                .filter_map(Value::as_str)
                .any(|name| names_limit(name, id, model)),
        ),
        None => (text(account, "provider") == Some("codex")).then_some(true),
    }
}

/// Whether something of the account has run out.
pub fn ran_out(account: &Value) -> bool {
    limits(account).iter().any(Limit::is_out)
}

/// Whether one of the resets `owner` has can be used now and helps with what ran out in `reading`,
/// the same account's usage (maybe another computer's newer reading of it). `expired` says whether
/// an RFC 3339 time has passed.
pub fn has_helpful_reset(owner: &Value, reading: &Value, expired: impl Fn(&str) -> bool) -> bool {
    if owner["resetCredits"].as_u64().unwrap_or(0) == 0 {
        return false;
    }
    let gone = |credit: &Value| {
        text(credit, "note").is_some_and(|note| note.to_ascii_lowercase().contains("paused"))
            || text(credit, "expiresAt").is_some_and(&expired)
    };
    match owner["resetCreditDetails"].as_array() {
        Some(credits) => credits
            .iter()
            .any(|credit| !gone(credit) && fit_of(reading, credit) == ResetFit::Helps),
        // Only a count: Codex's resets are all alike, a Claude one could be for one model.
        None => fit_of(reading, &Value::Null) == ResetFit::Helps,
    }
}

/// Every reset of the account is for a model that still has room.
pub fn only_idle_resets(account: &Value) -> bool {
    let credits = list(account, "resetCreditDetails");
    !credits.is_empty()
        && credits
            .iter()
            .all(|credit| !worth_suggesting(scope(credit), fit_of(account, credit)))
}

/// "Fable" when every one of these resets is only for Fable.
pub fn all_for(credits: &[Value]) -> Option<&str> {
    let first = scope(credits.first()?)?;
    credits
        .iter()
        .all(|credit| scope(credit) == Some(first))
        .then_some(first)
}

/// The plain line beside a one-model reset that wouldn't help now: "It only resets Fable's limit,
/// not the 7d limit that ran out." or "It only resets Fable's limit, which is 0% used."
pub fn only_resets_line(account: &Value, credit: &Value) -> Option<String> {
    let model = scope(credit)?;
    if fit_of(account, credit) == ResetFit::Helps {
        return None;
    }
    let windows = list(account, "usage");
    let ran_out = windows
        .iter()
        .zip(limits(account))
        .filter(|(_, limit)| limit.model.is_none() && limit.is_out())
        .max_by_key(|(_, limit)| !limit.short)
        .and_then(|(window, limit)| match limit.id {
            "fiveHour" => Some("5h"),
            "sevenDay" => Some("7d"),
            _ => text(window, "label"),
        });
    let used = windows
        .iter()
        .find(|window| text(window, "model").is_some_and(|own| own.eq_ignore_ascii_case(model)))
        .and_then(|window| window["usedPercent"].as_f64());
    Some(match (ran_out, used) {
        (Some(label), _) => {
            format!("It only resets {model}'s limit, not the {label} limit that ran out.")
        }
        (None, Some(used)) => {
            format!(
                "It only resets {model}'s limit, which is {}% used.",
                used.round()
            )
        }
        (None, None) => format!("It only resets {model}'s limit."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FABLE: &[&str] = &["seven_day_overage_included"];
    const ALL: &[&str] = &["five_hour", "seven_day", "seven_day_overage_included"];

    fn credit(clears: &[&str], scope: Option<&str>) -> Value {
        let mut credit = json!({"id": "g", "expiresAt": "2027-03-09T00:00:00Z", "clears": clears});
        if let Some(scope) = scope {
            credit["scope"] = json!(scope);
        }
        credit
    }

    fn claude(five_hour: f64, week: f64, fable: f64, credits: Vec<Value>) -> Value {
        json!({
            "provider": "claude", "resetCredits": credits.len(), "resetCreditDetails": credits,
            "usage": [
                {"id": "fiveHour", "label": "5h", "usedPercent": five_hour},
                {"id": "sevenDay", "label": "7d", "usedPercent": week},
                {"id": "Fable", "label": "Fable 7d", "model": "Fable", "usedPercent": fable},
                {"id": "spend", "label": "Extra", "usedPercent": 100},
            ],
        })
    }

    fn marked(account: &Value) -> bool {
        has_helpful_reset(account, account, |at| at < "2027-01-01")
    }

    #[test]
    fn a_fable_reset_is_only_marked_once_fable_ran_out() {
        let fable = || vec![credit(FABLE, Some("Fable")), credit(FABLE, Some("Fable"))];
        // The user's picture: the week full, Fable untouched, two resets for Fable.
        let picture = claude(4.0, 100.0, 0.0, fable());
        assert!(!marked(&picture));
        assert!(only_idle_resets(&picture));
        assert_eq!(all_for(&fable()), Some("Fable"));
        assert_eq!(
            only_resets_line(&picture, &fable()[0]).as_deref(),
            Some("It only resets Fable's limit, not the 7d limit that ran out.")
        );
        let ran_out = claude(4.0, 60.0, 100.0, fable());
        assert!(marked(&ran_out));
        assert!(!only_idle_resets(&ran_out));
        assert_eq!(only_resets_line(&ran_out, &fable()[0]), None);
        // Fable is out too, but the full week still stops everything after the reset.
        assert!(!marked(&claude(4.0, 100.0, 100.0, fable())));
        // A full 5h limit is back within hours.
        assert!(marked(&claude(100.0, 60.0, 100.0, fable())));
        let idle = claude(4.0, 60.0, 0.0, fable());
        assert!(!marked(&idle));
        assert_eq!(
            only_resets_line(&idle, &fable()[0]).as_deref(),
            Some("It only resets Fable's limit, which is 0% used.")
        );
    }

    #[test]
    fn a_reset_for_all_usage_is_marked_at_any_limit_it_clears() {
        let all = || vec![credit(ALL, None)];
        assert!(marked(&claude(100.0, 60.0, 0.0, all())));
        assert!(marked(&claude(4.0, 100.0, 0.0, all())));
        assert!(marked(&claude(4.0, 60.0, 100.0, all())));
        assert!(!marked(&claude(99.0, 99.6, 0.0, all())));
        assert!(!only_idle_resets(&claude(4.0, 10.0, 0.0, all())));
        // Among several, one that helps is enough.
        let both = vec![credit(FABLE, Some("Fable")), credit(ALL, None)];
        assert_eq!(all_for(&both), None);
        assert!(marked(&claude(4.0, 100.0, 0.0, both)));
    }

    #[test]
    fn an_unknown_paused_or_missing_reset_is_never_marked() {
        let mut unsaid = credit(&[], None);
        assert!(!marked(&claude(100.0, 100.0, 100.0, vec![unsaid.clone()])));
        unsaid.as_object_mut().unwrap().remove("clears");
        assert!(!marked(&claude(100.0, 100.0, 100.0, vec![unsaid])));
        let strange = credit(&["thirty_day"], None);
        assert!(!marked(&claude(100.0, 100.0, 100.0, vec![strange])));
        let mut paused = credit(ALL, None);
        paused["note"] = json!("Paused by Anthropic for now.");
        assert!(!marked(&claude(4.0, 100.0, 0.0, vec![paused])));
        let mut expired = credit(ALL, None);
        expired["expiresAt"] = json!("2026-12-31T00:00:00Z");
        assert!(!marked(&claude(4.0, 100.0, 0.0, vec![expired])));
        assert!(!marked(&claude(4.0, 100.0, 0.0, vec![])));
        // Only a count from a computer that could not read the details.
        let mut counted = claude(4.0, 100.0, 0.0, vec![credit(ALL, None)]);
        counted["resetCreditDetails"] = Value::Null;
        assert!(!marked(&counted));
    }

    #[test]
    fn a_codex_reset_clears_the_accounts_limits_as_before() {
        let codex = |week: f64, spark: f64, details: Value| {
            json!({
                "provider": "codex", "resetCredits": 1, "resetCreditDetails": details,
                "usage": [
                    {"id": "sevenDay", "usedPercent": week, "limitWindowSeconds": 604800},
                    {"id": "spark", "model": "Spark", "usedPercent": spark},
                ],
            })
        };
        let details = json!([{"id": "a", "expiresAt": null}]);
        assert!(marked(&codex(100.0, 0.0, details.clone())));
        assert!(marked(&codex(100.0, 0.0, Value::Null)));
        assert!(!marked(&codex(99.0, 100.0, details.clone())));
        assert!(!only_idle_resets(&codex(10.0, 0.0, details)));
    }

    #[test]
    fn another_models_limit_is_found_by_its_name() {
        assert!(names_limit("seven_day_opus", "Opus", Some("Opus")));
        assert!(!names_limit("seven_day_opus", "Fable", Some("Fable")));
        assert!(!names_limit("seven_day_oauth_apps", "sevenDay", None));
        assert!(!names_limit("seven_day", "Fable", Some("Fable")));
    }
}
