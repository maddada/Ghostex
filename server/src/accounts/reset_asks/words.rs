//! What the question, its answers and the line after a used reset say.

use std::collections::BTreeMap;

use chrono::{DateTime, Local, Utc};
use rusqlite::Connection;

use super::record::Answer;
use crate::accounts::{
    model::{DiscoveredAccount, Provider, SavedAccount},
    reset_watch::LAST_CALL_MINUTES,
    store,
};
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_needs_you::{GhostexQuestion, StatusNoteExtras};

/// One reset as the question names it.
pub(super) struct Shown {
    pub account: String,
    /// How much of the week the reset would give back.
    pub used_percent: Option<f64>,
    pub scope: Option<String>,
    /// The provider takes it only at a usage limit.
    pub requires_limit: bool,
    pub left: usize,
    pub expires: DateTime<Utc>,
}

pub(super) fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::Codex => "Codex",
    }
}

/// The account's short name, else its email, masked while Settings hides emails.
pub(super) fn account_name(account: &SavedAccount) -> String {
    let name = account.display_name();
    if crate::session_chat_notice::account_emails_hidden() {
        ghostex_gx_core::mask_account_text(&name)
    } else {
        name
    }
}

/// The week a reset clears: its model's own, or the account's.
pub(super) fn used_percent(account: &DiscoveredAccount, scope: Option<&str>) -> Option<f64> {
    account
        .usage
        .iter()
        .find(|window| match (scope, window.model.as_deref()) {
            (Some(scope), Some(model)) => model.eq_ignore_ascii_case(scope),
            (None, None) => window.id != "spend" && !window.is_short(),
            _ => false,
        })
        .map(|window| window.used_percent.clamp(0., 100.))
}

/// "Fri 25 Dec at 11:59".
pub(super) fn when(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .format("%a %-d %b at %-H:%M")
        .to_string()
}

pub(super) fn count(shown: &[Shown]) -> usize {
    shown.iter().map(|reset| reset.left).sum()
}

fn number(count: usize) -> String {
    [
        "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
    ]
    .get(count.wrapping_sub(2))
    .map_or_else(|| count.to_string(), |word| word.to_string())
}

pub(super) fn title(provider: Provider, shown: &[Shown]) -> String {
    let name = provider_name(provider);
    let Some(first) = shown.iter().map(|reset| reset.expires).min() else {
        return format!("A {name} reset expires soon");
    };
    let when = when(first);
    if count(shown) == 1 {
        return format!("A {name} reset expires {when}");
    }
    let together = shown.iter().all(|reset| reset.expires == first);
    format!(
        "{} {name} resets expire {}{when}",
        number(count(shown)),
        if together { "" } else { "from " },
    )
}

/// One account's reset, in one line of the question or of the prepared prompt.
pub(super) fn reset_line(reset: &Shown, with_time: bool) -> String {
    let mut line = match (reset.used_percent, &reset.scope) {
        (Some(used), Some(model)) => {
            format!("{} has used {used:.0}% of its {model} week.", reset.account)
        }
        (Some(used), None) => format!("{} has used {used:.0}% of its week.", reset.account),
        (None, _) => format!("Account: {}.", reset.account),
    };
    if reset.left > 1 {
        line.push_str(&format!(" It has {} resets.", reset.left));
    }
    if let Some(model) = &reset.scope {
        line.push_str(&format!(" Clears {model}'s weekly limit only."));
    }
    if reset.requires_limit {
        line.push_str(" Only works at a usage limit.");
    }
    if with_time {
        line.push_str(&format!(" Expires {}.", when(reset.expires)));
    }
    line
}

fn detail(shown: &[Shown], auto_redeem: bool) -> String {
    let one = count(shown) == 1;
    let together = shown
        .windows(2)
        .all(|pair| pair[0].expires == pair[1].expires);
    let lines: Vec<String> = shown
        .iter()
        .map(|reset| reset_line(reset, !together))
        .collect();
    let accounts = if lines.len() > 1 {
        lines
            .iter()
            .map(|line| format!("- {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        lines.join("")
    };
    let then = if auto_redeem {
        format!(
            "Auto-redeem uses {} {LAST_CALL_MINUTES} minutes before. Plan work for {}?",
            if one { "it" } else { "them" },
            if one { "it" } else { "them" },
        )
    } else {
        "A reset gives back what is used.".to_string()
    };
    let gap = if lines.len() > 1 { "\n\n" } else { " " };
    format!("{accounts}{gap}{then}")
}

/// The answers a question offers, and what each one means.
pub(super) fn answers(auto_redeem: bool, one: bool) -> Vec<(&'static str, Answer)> {
    match (auto_redeem, one) {
        (true, _) => vec![("Plan work", Answer::Plan), ("No thanks", Answer::NoWork)],
        (false, true) => vec![
            ("Plan work, then use it", Answer::Plan),
            ("Just use it", Answer::Use),
            ("Let it expire", Answer::Expire),
        ],
        (false, false) => vec![
            ("Plan work, then use them", Answer::Plan),
            ("Just use them", Answer::Use),
            ("Let them expire", Answer::Expire),
        ],
    }
}

/// What `words` answer, on a question that offers the plural, the singular or the work answers.
pub(super) fn answer_of(words: &str, auto_redeem: bool) -> Option<Answer> {
    let words = words.trim();
    [true, false]
        .into_iter()
        .flat_map(|one| answers(auto_redeem, one))
        .find(|(label, _)| label.eq_ignore_ascii_case(words))
        .map(|(_, answer)| answer)
}

pub(super) fn question(provider: Provider, shown: &[Shown], auto_redeem: bool) -> GhostexQuestion {
    let one = count(shown) == 1;
    let offered = answers(auto_redeem, one);
    let used = if shown.iter().all(|reset| reset.requires_limit) {
        "Used at the limit.".to_string()
    } else {
        format!(
            "Used at the limit, or {LAST_CALL_MINUTES} minutes before {}.",
            if one { "it expires" } else { "they expire" }
        )
    };
    let mut details = BTreeMap::new();
    for (label, answer) in &offered {
        let text = match answer {
            // With Auto-redeem on the yes still adds this.
            Answer::Plan if auto_redeem => {
                "Opens a message you can change. Also used at the limit.".to_string()
            }
            Answer::Plan => "Opens Ghostex AI with a message you can change.".to_string(),
            Answer::Use => used.clone(),
            Answer::Expire => format!(
                "Nothing uses {} on its own, not even Auto-redeem.",
                if one { "it" } else { "them" }
            ),
            _ => continue,
        };
        details.insert(label.to_string(), text);
    }
    GhostexQuestion {
        title: title(provider, shown),
        detail: detail(shown, auto_redeem),
        recommended: offered[0].0.to_string(),
        opens_chat: vec![offered[0].0.to_string()],
        from_autopilot: false,
        answers: offered.iter().map(|(label, _)| label.to_string()).collect(),
        answer_details: details,
    }
}

/// The Inbox's line once resets of a question were used. `false` without a chat to show it in.
pub(in crate::accounts) fn post_used(
    state: &AppState,
    db: &Connection,
    provider: Provider,
    accounts: &[SavedAccount],
) -> bool {
    let name = provider_name(provider);
    let title = match accounts.len() {
        1 => format!("Used a {name} reset"),
        many => format!("Used {many} {name} resets"),
    };
    let lines: Vec<String> = accounts
        .iter()
        .map(|account| format!("{}: its limits are fresh again.", account_name(account)))
        .collect();
    post(state, db, &title, &lines)
}

/// The Inbox's line when resets the user said yes to expired anyway.
pub(super) fn post_unused(
    state: &AppState,
    db: &Connection,
    provider: Provider,
    account_ids: &[String],
) {
    let name = provider_name(provider);
    let title = match account_ids.len() {
        1 => format!("A {name} reset expired unused"),
        many => format!("{} {name} resets expired unused", number(many)),
    };
    let accounts = store::read(db).map(|r| r.accounts).unwrap_or_default();
    let lines: Vec<String> = accounts
        .iter()
        .filter(|account| account_ids.contains(&account.id))
        .map(|account| {
            format!(
                "{}: Ghostex couldn't use it in time.",
                account_name(account)
            )
        })
        .collect();
    post(state, db, &title, &lines);
}

fn post(state: &AppState, db: &Connection, title: &str, lines: &[String]) -> bool {
    let Some(chief) = crate::chief::read_record(db) else {
        return false;
    };
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    crate::session_needs_you::add_auto_status_note_with_extras(
        state,
        db,
        &repository,
        &chief.project_id,
        &chief.session_id,
        title,
        &lines.join("\n\n"),
        "",
        "",
        "",
        StatusNoteExtras {
            // The same words next month are news again.
            allow_same_title: true,
            ..StatusNoteExtras::default()
        },
    )
    .is_some()
}
