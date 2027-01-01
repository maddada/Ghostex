use super::{
    apply_codex_usage, discover_row, json_command_env, parse_codex_usage, DiscoveredAccount,
    Provider,
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

/// CDXC:AgentProviders 2027-01-02 DECISION:
/// User: "Make ghostex use it also." Use Codex Swap's concurrent usage reader when list advertises the selected-account protocol. Older helpers still need direct reads. Never retry a batch over HTTP because any subset of its requests may already have completed.
pub(super) fn discover(home: &Path, rows: &[Value]) -> Vec<DiscoveredAccount> {
    discover_with(home, rows, |input| {
        json_command_env(
            home,
            "xswap",
            &["usage", "--batch", "--json"],
            &[],
            Some(input),
        )
    })
}

fn discover_with(
    home: &Path,
    rows: &[Value],
    fetch: impl FnOnce(Vec<u8>) -> Result<Value, String>,
) -> Vec<DiscoveredAccount> {
    let mut accounts = Vec::new();
    let mut selected = BTreeMap::new();
    for row in rows {
        let Some(mut account) = discover_row(home, Provider::Codex, row, false) else {
            continue;
        };
        if account.status == "ready" {
            account.usage_error = Some(message("unavailable"));
            if let Some(key) = row["usageKey"].as_str().filter(|key| !key.is_empty()) {
                selected.insert(account.selector.clone(), key);
            }
        }
        accounts.push(account);
    }
    if selected.is_empty() {
        return accounts;
    }
    let input = serde_json::to_vec(&selected).expect("slot and owner keys are strings");
    let Ok(reply) = fetch(input) else {
        return accounts;
    };
    for account in &mut accounts {
        if account.status != "ready" {
            continue;
        }
        let Some(key) = selected.get(&account.selector) else {
            continue;
        };
        let Some(row) = matching_row(&reply, &account.selector, key) else {
            continue;
        };
        if !row["error"].is_null() {
            account.usage_error = Some(message(row["error"].as_str().unwrap_or_default()));
            continue;
        }
        let Some(fetched_at) = row["fetchedAt"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        else {
            continue;
        };
        let credits = if row["creditError"].is_null() {
            super::super::reset_credits::parse(&row["credits"], chrono::Utc::now())
        } else {
            Err(message(row["creditError"].as_str().unwrap_or_default()))
        };
        account.usage_error = None;
        apply_codex_usage(
            account,
            parse_codex_usage(&row["usage"]),
            credits,
            fetched_at.to_rfc3339(),
        );
    }
    accounts
}

fn matching_row<'a>(reply: &'a Value, selector: &str, key: &str) -> Option<&'a Value> {
    let number = selector.parse::<u64>().ok()?;
    let mut matches = reply["accounts"]
        .as_array()?
        .iter()
        .filter(|row| row["number"].as_u64() == Some(number));
    let row = matches.next()?;
    (matches.next().is_none() && row["usageKey"].as_str() == Some(key)).then_some(row)
}

fn message(code: &str) -> String {
    match code {
        "expired" => "Sign in again to refresh account usage.",
        "limited" => "Usage requests are temporarily limited. Ghostex will try again.",
        "invalid" => "The usage service returned an invalid response.",
        "identity" => "This account's login identity changed. Reconnect it.",
        "login" => "Sign in again to read usage.",
        _ => "Usage could not be refreshed. Ghostex will try again.",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_a_replaced_member_and_ambiguous_slots() {
        let row = json!({"number":1, "usageKey":"member-a"});
        let reply = json!({"accounts":[{"number":2,"usageKey":"member-b"},row]});
        assert_eq!(matching_row(&reply, "1", "member-a"), Some(&row));
        assert!(matching_row(&reply, "1", "member-b").is_none());
        assert!(matching_row(&json!({"accounts":[row,row]}), "1", "member-a").is_none());
    }

    #[test]
    fn one_selected_batch_keeps_good_rows_and_isolates_missing_and_failed_reads() {
        let home = Path::new("stand-in");
        let rows: Vec<_> = (1..=5).map(|n| json!({
            "number":n,"accountId":"shared","userId":format!("member-{n}"),
            "usageKey":format!("owner-{n}"),"loginStatus":if n == 5 {"login_required"} else {"present"}
        })).collect();
        let result = discover_with(home, &rows, |input| {
            assert_eq!(
                serde_json::from_slice::<Value>(&input).unwrap(),
                json!({
                    "1":"owner-1","2":"owner-2","3":"owner-3","4":"owner-4"
                })
            );
            let usage = json!({
                "rate_limit":{"primary_window":{"used_percent":25,"limit_window_seconds":18000}},
                "rate_limit_reset_credits":{"available_count":3}
            });
            Ok(json!({"accounts":[
                {"number":4,"usageKey":"owner-4","usage":usage,"fetchedAt":"2027-01-01T00:00:00Z","creditError":"limited"},
                {"number":2,"usageKey":"owner-2","error":"expired"},
                {"number":1,"usageKey":"owner-1","usage":usage,"fetchedAt":"2027-01-01T00:00:00Z",
                 "credits":{"credits":[{"id":"first"},{"id":"old","expires_at":1}]}}
            ]}))
        });
        assert_eq!(result[0].usage[0].used_percent, 25.);
        assert_eq!(result[0].reset_credits, Some(1));
        assert_eq!(
            result[0].reset_credit_details.as_ref().unwrap()[0].id,
            "first"
        );
        assert_eq!(result[1].usage_error, Some(message("expired")));
        assert_eq!(result[2].usage_error, Some(message("unavailable")));
        assert_eq!(result[3].reset_credits, Some(3));
        assert_eq!(result[3].reset_credits_error, Some(message("limited")));
        assert_eq!(result[4].status, "loginRequired");
        let failed = discover_with(home, &rows, |_| Err("stand-in failed".into()));
        assert!(failed[..4]
            .iter()
            .all(|row| row.usage.is_empty() && row.usage_error == Some(message("unavailable"))));
    }
}
