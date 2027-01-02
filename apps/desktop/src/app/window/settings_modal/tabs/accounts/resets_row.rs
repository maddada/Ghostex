//! An account's limit resets, the last row of its Usage: how many are left and when the first one
//! goes, which opens to one line for each (what it clears, when it expires, its own Use…) and to
//! when one was last used, and by whom.
//!
//! CDXC:AgentProviders 2027-01-01 DECISION:
//! User, of the row that showed only a count and one date: "this is bad here the reset, i can't see anything about my resets pls fix". Picked "One line that opens" (Q4165). Each line says what its reset clears, also one that covers all usage: here that supersedes "an all-usage reset shows no label" (2026-12-15, server/src/accounts/claude_resets.rs `scope`). A reset that works only at a limit keeps its expiry beside that.
//! SEE-ALSO: server/src/accounts/last_reset.rs (who used the last one), packages/gx-protocol/src/limit_resets.rs (which limits a reset clears).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    Off, SizedButtonSize, SizedButtonVariant, settings_list_item_wrapped, settings_note_row,
    settings_sized_button,
};
use super::super::super::palette::SettingsPalette;
use super::super::machine_picker::store_choices;
use super::AccountsTab;
use super::client::AccountsClient;
use super::computers::ComputerRead;
use super::data::{Account, UsageWindow, date};
use super::widgets::{card_label, fold_row};
use chrono::{DateTime, Utc};
use ghostex_gx_protocol::limit_resets;
use ghostex_i18n::{tr, tr_args, tr_sent};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::HashMap;

/// One reset the account can use.
struct Reset {
    /// "<id>#<n>": the resets of one grant share its id.
    key: String,
    id: String,
    raw: Value,
    expires: Option<DateTime<Utc>>,
}

/// The account's resets, the first to expire first.
fn resets(account: &Account) -> Vec<Reset> {
    let mut seen = HashMap::<String, usize>::new();
    let mut resets: Vec<Reset> = account.raw["resetCreditDetails"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|raw| {
            let id = raw["id"].as_str()?.to_string();
            let count = seen.entry(id.clone()).or_default();
            *count += 1;
            Some(Reset {
                key: format!("{id}#{count}"),
                id,
                raw: raw.clone(),
                expires: raw["expiresAt"]
                    .as_str()
                    .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| at.to_utc()),
            })
        })
        .collect();
    resets.sort_by_key(|reset| reset.expires.unwrap_or(DateTime::<Utc>::MAX_UTC));
    resets
}

/// "5 hours", "7 days", "Fable's week".
fn limit_words(window: &UsageWindow) -> String {
    match window.model.as_deref() {
        Some(model) if window.limit_window_seconds.is_none_or(|s| s == 604_800.0) => {
            tr_args("{model}'s week", &[("model", model)])
        }
        _ => tr_text(card_label(window)).to_string(),
    }
}

fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => tr_args(
            "{first} and {last}",
            &[("first", &rest.join(", ")), ("last", last)],
        ),
    }
}

/// The limits of the account this reset clears; empty when its computer doesn't say.
fn cleared(account: &Account, reset: &Reset) -> Vec<UsageWindow> {
    // `usage_bars` keeps only a Claude account's two fullest limits; a Codex reset is about the
    // account's own limits, not those of a single model.
    let limits = match account.provider().as_str() {
        "claude" => account.usage(),
        _ => account.usage_bars(),
    };
    limits
        .into_iter()
        .filter(|window| {
            limit_resets::clears_limit(
                &account.raw,
                &reset.raw,
                &window.id,
                window.model.as_deref(),
            ) == Some(true)
        })
        .collect()
}

/// "Clears 5 hours and 7 days", "Clears only Fable's week".
fn clears_words(account: &Account, reset: &Reset) -> String {
    let limits = cleared(account, reset);
    let names: Vec<String> = limits.iter().map(limit_words).collect();
    match limit_resets::scope(&reset.raw) {
        Some(model) => tr_args(
            "Clears only {limit}",
            &[(
                "limit",
                &names
                    .first()
                    .cloned()
                    .unwrap_or_else(|| tr_args("{model}'s week", &[("model", model)])),
            )],
        ),
        None if names.is_empty() => tr("Clears this account's limits").to_string(),
        None => tr_args("Clears {limits}", &[("limits", &joined(&names))]),
    }
}

/// "in 29 days", "in 5 hours".
fn in_words(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let left = at - now;
    let count = |count: i64| count.to_string();
    match (left.num_days(), left.num_hours()) {
        (_, ..=0) => tr("within the hour").to_string(),
        (0, 1) => tr("in 1 hour").to_string(),
        (0, hours) => tr_args("in {count} hours", &[("count", &count(hours))]),
        (1, _) => tr("in 1 day").to_string(),
        (days, _) => tr_args("in {count} days", &[("count", &count(days))]),
    }
}

fn expires_words(reset: &Reset) -> Option<String> {
    let at = reset.expires?;
    Some(tr_args(
        "Expires {time}, {left}",
        &[
            (
                "time",
                &date(at.with_timezone(&chrono::Local), "%a %-d %b, {time}"),
            ),
            ("left", &in_words(at, Utc::now())),
        ],
    ))
}

/// The line under "2 resets left": "Both expire 20 Feb", "The first expires 30 Jan".
fn first_goes(resets: &[Reset]) -> Option<String> {
    let day = |at: DateTime<Utc>| date(at.with_timezone(&chrono::Local), "%-d %b");
    let first = day(resets.first()?.expires?);
    let same = resets
        .iter()
        .all(|reset| reset.expires.map(day).as_ref() == Some(&first));
    let day = [("day", first.as_str())];
    Some(match (resets.len(), same) {
        (1, _) => tr_args("Expires {day}", &day),
        (2, true) => tr_args("Both expire {day}", &day),
        (_, true) => tr_args("All expire {day}", &day),
        (_, false) => tr_args("The first expires {day}", &day),
    })
}

/// What using this reset now does, for its "Use this reset now?".
fn confirm_words(account: &Account, reset: &Reset, left: i64) -> String {
    let limits = cleared(account, reset);
    let used = |window: &UsageWindow| {
        tr_args(
            "{limit} ({used}% used)",
            &[
                ("limit", &limit_words(window)),
                ("used", &(window.used_percent.round() as i64).to_string()),
            ],
        )
    };
    let names: Vec<String> = limits.iter().map(used).collect();
    let does = match limit_resets::scope(&reset.raw) {
        Some(model) => {
            // An older computer names the model, not the limits.
            let limit = if names.is_empty() {
                tr_args("{model}'s week", &[("model", model)])
            } else {
                joined(&names)
            };
            tr_args(
                "It clears only {limit}. The other limits stay as they are.",
                &[("limit", &limit)],
            )
        }
        None if names.is_empty() => tr("It clears this account's limits.").to_string(),
        None => tr_args("It clears {limits}.", &[("limits", &joined(&names))]),
    };
    let after = match left - 1 {
        ..=0 => tr("You have no resets left after this.").to_string(),
        1 => tr("You have 1 reset left after this.").to_string(),
        count => tr_args(
            "You have {count} resets left after this.",
            &[("count", &count.to_string())],
        ),
    };
    format!("{does} {after} {}", tr("It can't be undone."))
}

/// "Last used Mon 14 Dec, 4:20 PM, by an agent in the chat “Fix the login page”". `computer` is
/// where, when it isn't the one the page shows.
fn last_used_words(last: &Value, shown: &str, computer: Option<&str>) -> Option<String> {
    let at = DateTime::parse_from_rfc3339(last["at"].as_str()?).ok()?;
    let time = date(at.with_timezone(&chrono::Local), "%a %-d %b, {time}");
    let text = |key: &str| last[key].as_str().filter(|text| !text.is_empty());
    let time = ("time", time.as_str());
    let (used, place) = match (last["by"].as_str(), text("chat"), text("name")) {
        (Some("agent"), Some(chat), _) => (
            tr_args(
                "Last used {time}, by an agent in the chat “{chat}”",
                &[time, ("chat", chat)],
            ),
            computer,
        ),
        (Some("agent"), None, _) => (tr_args("Last used {time}, by an agent", &[time]), computer),
        (Some("autopilot"), ..) => (tr_args("Last used {time}, by Autopilot", &[time]), computer),
        (Some("phone"), _, Some(name)) => (
            tr_args(
                "Last used {time}, from the phone {name}",
                &[time, ("name", name)],
            ),
            None,
        ),
        (Some("phone"), ..) => (tr_args("Last used {time}, from a phone", &[time]), None),
        _ => (
            tr_args(
                "Last used {time}, from {computer}",
                &[time, ("computer", computer.unwrap_or(shown))],
            ),
            None,
        ),
    };
    Some(match place {
        Some(computer) => tr_args(
            "{used}, on {computer}",
            &[("used", &used), ("computer", computer)],
        ),
        None => used,
    })
}

impl AccountsTab {
    /// The newest use any connected computer knows of: each logs only its own.
    fn last_used(&self, account: &Account, cx: &Context<Self>) -> Option<String> {
        let shown = self.client.read(cx).machine().map(str::to_string);
        let here = self
            .shown_machine_name(cx)
            .unwrap_or_else(|| tr("this computer").to_string());
        let mut uses = vec![(account.raw["lastReset"].clone(), None)];
        for choice in store_choices(self.store.read(cx)) {
            let key = choice.machine_id.as_deref().unwrap_or("local");
            if choice.machine_id == shown {
                continue;
            }
            if let Some((ComputerRead::Read(state), _)) = self.computer_reads.get(key)
                && let Some(other) = state
                    .accounts()
                    .into_iter()
                    .find(|a| a.id() == account.id())
            {
                uses.push((other.raw["lastReset"].clone(), Some(choice.name)));
            }
        }
        let at = |last: &Value| {
            last["at"]
                .as_str()
                .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        };
        let (last, computer) = uses
            .into_iter()
            .filter(|(last, _)| at(last).is_some())
            .max_by_key(|(last, _)| at(last))?;
        last_used_words(&last, &here, computer.as_deref())
    }

    pub(super) fn reset_rows(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        busy: Off,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(count) = account.reset_credits() else {
            return Vec::new();
        };
        let id = account.id();
        let draft = self.editor_draft(account);
        let resets = if count > 0 {
            resets(account)
        } else {
            Vec::new()
        };
        let last = self.last_used(account, cx);
        let title = match count {
            ..=0 => tr("No resets left").to_string(),
            1 => tr("1 reset left").to_string(),
            count => tr_args("{count} resets left", &[("count", &count.to_string())]),
        };
        // What came of the last Use stands where the date was.
        let notice = draft.reset_notice.as_deref().map(tr_sent);
        if resets.is_empty() {
            return vec![settings_list_item_wrapped(
                p,
                title,
                // The last use can name a chat or a phone.
                div()
                    .children(
                        notice
                            .or(last)
                            .map(crate::app::screenshot_mode::masked_string),
                    )
                    .into_any_element(),
                None,
            )];
        }
        let open = draft.resets_open;
        let toggled = id.clone();
        let mut rows = vec![fold_row(
            p,
            SharedString::from(format!("account-{id}-resets")),
            open,
            title,
            notice.or_else(|| first_goes(&resets)),
            move |page: &mut Self, _window, cx| {
                page.update_editor(&toggled, cx, |draft| {
                    draft.resets_open = !draft.resets_open;
                    draft.confirm_reset = None;
                })
            },
            cx,
        )];
        if !open {
            return rows;
        }
        for reset in &resets {
            rows.push(if draft.confirm_reset.as_ref() == Some(&reset.key) {
                self.confirm_row(p, account, reset, count, busy, draft.reset_busy, cx)
            } else {
                self.reset_row(p, account, reset, busy.or(draft.reset_busy), cx)
            });
        }
        rows.extend(last.map(|last| settings_note_row(p, last)));
        rows
    }

    fn reset_row(
        &self,
        p: &SettingsPalette,
        account: &Account,
        reset: &Reset,
        off: Off,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, key) = (account.id(), reset.key.clone());
        let detail = v_flex().children(expires_words(reset)).children(
            reset.raw["note"]
                .as_str()
                .filter(|note| !note.trim().is_empty())
                .map(tr_sent),
        );
        let ask = settings_sized_button(
            p,
            SharedString::from(format!("account-reset-{key}-use")),
            "Use…",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            off,
            None,
            move |page: &mut Self, _window, cx| {
                page.update_editor(&id, cx, |draft| {
                    draft.confirm_reset = Some(key.clone());
                    draft.reset_notice = None;
                })
            },
            cx,
        );
        settings_list_item_wrapped(
            p,
            clears_words(account, reset),
            detail.into_any_element(),
            Some(ask),
        )
    }

    /// "Use this reset now?" in the reset's own place.
    #[allow(clippy::too_many_arguments)]
    fn confirm_row(
        &self,
        p: &SettingsPalette,
        account: &Account,
        reset: &Reset,
        count: i64,
        busy: Off,
        applying: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let title = match limit_resets::scope(&reset.raw) {
            Some(scope) => tr_args("Use this {scope} reset now?", &[("scope", scope)]),
            None => tr("Use this reset now?").to_string(),
        };
        let cancel_id = id.clone();
        let cancel = settings_sized_button(
            p,
            "cancel-account-reset",
            "Cancel",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            applying,
            None,
            move |page: &mut Self, _window, cx| {
                page.update_editor(&cancel_id, cx, |draft| draft.confirm_reset = None)
            },
            cx,
        );
        let credit = reset.id.clone();
        let confirm = settings_sized_button(
            p,
            "use-account-reset",
            if applying {
                "Applying…"
            } else {
                "Use one reset"
            },
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            busy.or(applying),
            None,
            move |page: &mut Self, _window, cx| page.use_reset(&id, &credit, cx),
            cx,
        );
        settings_list_item_wrapped(
            p,
            title,
            div()
                .child(confirm_words(account, reset, count))
                .into_any_element(),
            Some(
                h_flex()
                    .gap(px(8.0))
                    .child(cancel)
                    .child(confirm)
                    .into_any_element(),
            ),
        )
    }

    /// Spends the reset the user confirmed, unless a refresh showed meanwhile that it is gone.
    fn use_reset(&mut self, id: &str, credit: &str, cx: &mut Context<Self>) {
        let there = self.client.read(cx).data.as_ref().is_some_and(|data| {
            data.accounts()
                .iter()
                .any(|a| a.id() == id && resets(a).iter().any(|reset| reset.id == credit))
        });
        if !there {
            return;
        }
        self.update_editor(id, cx, |draft| draft.reset_busy = true);
        let this = cx.weak_entity();
        let request = format!("accounts-{}", Utc::now().timestamp_micros());
        let machine = self.shown_machine.clone();
        let result_id = id.to_string();
        AccountsClient::call(
            &self.client,
            json!({"operation": "redeemReset", "id": id, "creditId": credit, "requestId": request}),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if machine != page.shown_machine {
                        return;
                    }
                    let note = match result {
                        Ok(value) => value["message"]
                            .as_str()
                            .unwrap_or("Check the refreshed usage.")
                            .to_string(),
                        Err(error) => error,
                    };
                    page.update_editor(&result_id, cx, |draft| {
                        draft.confirm_reset = None;
                        draft.reset_busy = false;
                        draft.reset_notice = Some(note);
                    });
                    page.account_request(json!({ "operation": "list", "refresh": true }), None, cx);
                });
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reset_for_one_model_says_so_without_its_limits() {
        let account = Account {
            raw: json!({
                "provider": "claude",
                "status": "ready",
                "resetCredits": 1,
                "resetCreditDetails": [{ "id": "grant", "expiresAt": null, "scope": "Fable" }],
            }),
        };
        let resets = resets(&account);
        let words = confirm_words(&account, &resets[0], 1);
        assert!(words.starts_with("It clears only Fable's week."), "{words}");
    }
}
