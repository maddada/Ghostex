//! Usage's Limits list: each account once across every computer, with its newest reading.
//!
//! CDXC:AgentProviders 2026-12-05 DECISION:
//! User, of Usage's Limits showing one account up to three times (once per computer that reads it):
//! "in usage i see the same account multiple times please fix. show only once latest one pls."
//! Copies are the sidebar's own (`distinct_account_copies`: the same provider and account id, which
//! gxserver derives from the login, not the computer), plus a CLIProxyAPI hub copy whose login is a
//! Claude Swap or Codex Swap account shown here (`same_login`: provider, email and workspace). The
//! card shows the copy with readable limits and the newest `usageUpdatedAt`, so a copy that could
//! not read its limits never hides one that could; it keeps the sidebar's name for the account and
//! names no computer when the account is on more than one.
//! SEE-ALSO: apps/desktop/src/app/titlebar/account_usage.rs (`distinct_account_copies`).

use ghostex_gx_chat_core::menus::limits_cards::limits_card_key;
use serde_json::{Value, json};

use crate::app::titlebar::account_readings::newest_reading;
use crate::app::titlebar::account_usage::{distinct_account_copies, same_login};

/// How many computers have a copy of the card's account (set on each row this returns).
pub(super) const ON_COMPUTERS: &str = "limitsOnComputers";

/// One row per account in `accounts` (every computer's, as the sidebar keeps them), in the
/// sidebar's order.
pub(super) fn limits_accounts(accounts: &[Value]) -> Vec<Value> {
    let mut groups = distinct_account_copies(accounts);
    // The hub copies the sidebar hides behind their Swap account join that account's group.
    let grouped = |groups: &Vec<Vec<&Value>>, account: &Value| {
        groups
            .iter()
            .flatten()
            .any(|copy| std::ptr::eq(*copy, account))
    };
    for hub in accounts.iter().filter(|account| account["hub"] == true) {
        if grouped(&groups, hub) {
            continue;
        }
        match groups.iter_mut().find(|copies| {
            copies
                .iter()
                .any(|copy| copy["hub"] != true && same_login(copy, hub))
        }) {
            Some(copies) => copies.push(hub),
            // Its Swap twin is a login no computer shows: the hub copy keeps its own card.
            None => groups.push(vec![hub]),
        }
    }
    groups.into_iter().map(|copies| one_row(&copies)).collect()
}

/// The group's card: the newest readable copy's limits under the shown copy's name.
fn one_row(copies: &[&Value]) -> Value {
    let shown = copies[0];
    let newest = newest_reading(copies).unwrap_or(shown);
    let mut row = newest.clone();
    if !std::ptr::eq(newest, shown) {
        for key in ["name", "email", "indicator", "selector"] {
            match shown.get(key) {
                Some(value) => row[key] = value.clone(),
                None => {
                    if let Some(object) = row.as_object_mut() {
                        object.remove(key);
                    }
                }
            }
        }
    }
    let computers: std::collections::BTreeSet<&str> = copies
        .iter()
        .map(|copy| match copy["titlebarMachine"].as_str() {
            None | Some("") => "local",
            Some(machine) => machine,
        })
        .collect();
    row[ON_COMPUTERS] = json!(computers.len());
    // The card keeps its place in the saved order whichever copy's reading it shows.
    let key = limits_card_key(shown);
    if !key.is_empty() {
        row["limitsKey"] = json!(key);
    }
    row
}
