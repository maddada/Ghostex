//! The one reminder before a Claude sign-in ends, and before a cloud box token does.
//!
//! CDXC:AgentProviders 2026-12-25 DECISION:
//! User picked option A on the page "Claude setup token: what it can do for your accounts" (Q2916):
//! "Each account shows when its sign-in ends. A week before, you get one reminder with a button.
//! Cloud Boxes shows the token's end date, and Remove tells you how to end it at Claude too."
//! A claude.ai sign-in ends on a fixed day (about 30 days after it was made) however much it is
//! used, and until then only a failed chat said so.
//!
//! Claude Swap gives the day (`loginExpiresAt` in `cswap list --json`); a login saved before Claude
//! Code recorded it has none, and then nothing is shown or said. One bell row, system notification
//! and phone push per sign-in: what was said is kept by account and end day, so a new sign-in (a
//! later day) starts fresh and marks the old row read.
//! An account's one-year token has one reminder too, whichever uses it: cloud boxes, the user's
//! other computers (long_token/) or both. Only the computer that made it reminds; the ones it was
//! sent to show its end day.
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User, on the wizard's page, which said "Ghostex reminds you a month before": "ok let's do 1 year
//! sign in, implement the wizard". So a one-year token that computers use is reminded of 30 days
//! before, one row for all that end together, and a normal sign-in that such a token will take over
//! from is not reminded of, except on a computer where the user goes on signing in.
//! SEE-ALSO: endpoint_state.rs (`signInEndsAt`, `signInEndsSoon`),
//! ../cloud_boxes/long_token.rs (`tokens_end`),
//! apps/desktop/src/app/titlebar/account_reset.rs (where a click lands).

use chrono::{DateTime, Duration as Span, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{endpoint::account_id, model::*, store};
use crate::{
    domain::DomainStateError,
    notification_feed::store::{
        account_notification_session_id, insert_notification_feed_row, mark_notification_read,
        NewNotificationFeedRow, ACCOUNT_NOTIFICATION_PROJECT_ID, NOTIFICATION_FEED_KIND_CUSTOM,
    },
    server::AppState,
};

/// The bell row's account id prefixes: a click opens the account in Settings > Accounts, or
/// Settings > Cloud Boxes for a token that only boxes use.
pub(crate) const BELL_SIGN_IN_PREFIX: &str = "signin:";
pub(crate) const BELL_BOX_TOKEN_PREFIX: &str = "boxtoken:";

const REMIND_DAYS: i64 = 7;
const REMIND_TOKEN_DAYS: i64 = 30;
const STATE_KEY: &str = "accounts.signInEnds.v1";
/// Two end times this close belong to one sign-in: renewing its short-lived token can move the
/// recorded time a little.
const SAME_SIGN_IN_HOURS: i64 = 24;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum What {
    SignIn,
    /// The account's one-year token. Named after boxes, which had it first, so a reminder given
    /// before computers could use it still counts.
    BoxToken,
}

/// A reminder that was given.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Said {
    what: What,
    account_id: String,
    ends_at: DateTime<Utc>,
    notification_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Ending {
    what: What,
    account_id: String,
    name: String,
    ends_at: DateTime<Utc>,
    /// A token that computers use, made in Settings > Accounts.
    on_computers: bool,
}

fn parse(at: &str) -> Option<DateTime<Utc>> {
    Some(DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc))
}

/// The day is close enough to say so (a week) and not past.
pub(crate) fn soon(ends_at: Option<&str>, now: DateTime<Utc>) -> bool {
    ends_at.and_then(parse).is_some_and(|at| is_soon(at, now))
}

fn is_soon(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    at > now && at <= now + Span::days(REMIND_DAYS)
}

/// The same for a one-year token: a month.
pub(crate) fn token_soon(ends_at: Option<DateTime<Utc>>) -> bool {
    let now = Utc::now();
    ends_at.is_some_and(|at| at > now && at <= now + Span::days(REMIND_TOKEN_DAYS))
}

pub(crate) fn token_soon_text(ends_at: Option<&str>) -> bool {
    token_soon(ends_at.and_then(parse))
}

impl Ending {
    fn is_soon(&self, now: DateTime<Utc>) -> bool {
        let days = if self.on_computers {
            REMIND_TOKEN_DAYS
        } else {
            REMIND_DAYS
        };
        self.ends_at > now && self.ends_at <= now + Span::days(days)
    }
}

fn same_sign_in(a: DateTime<Utc>, b: DateTime<Utc>) -> bool {
    (a - b).num_hours().abs() < SAME_SIGN_IN_HOURS
}

/// What to say now, and which earlier reminders no longer hold (the account signed in again, its
/// day passed, or its box token was removed). `endings` are every known end day, near or not; a
/// sign-in missing from them only could not be read, so its reminder stays.
fn decide(said: &[Said], endings: &[Ending], now: DateTime<Utc>) -> (Vec<Ending>, Vec<Said>) {
    let covers = |said: &Said, ending: &Ending| {
        said.what == ending.what
            && said.account_id == ending.account_id
            && same_sign_in(said.ends_at, ending.ends_at)
    };
    let fresh = endings
        .iter()
        .filter(|ending| ending.is_soon(now))
        .filter(|ending| !said.iter().any(|said| covers(said, ending)))
        .cloned()
        .collect();
    let over = said
        .iter()
        .filter(|said| {
            let known = endings
                .iter()
                .any(|ending| ending.what == said.what && ending.account_id == said.account_id);
            said.ends_at <= now
                || (said.what == What::BoxToken && !known)
                || endings.iter().any(|ending| {
                    ending.what == said.what
                        && ending.account_id == said.account_id
                        && !same_sign_in(said.ends_at, ending.ends_at)
                })
        })
        .cloned()
        .collect();
    (fresh, over)
}

fn read_said(db: &Connection) -> Result<Vec<Said>, DomainStateError> {
    let raw: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [STATE_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(store::error)?;
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

fn write_said(db: &Connection, said: &[Said]) -> Result<(), DomainStateError> {
    let raw = serde_json::to_string(said).map_err(store::error)?;
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        rusqlite::params![STATE_KEY, raw, Utc::now().to_rfc3339()],
    )
    .map_err(store::error)?;
    Ok(())
}

/// Every known end day of the accounts used on this computer. An account the user turned off, or
/// said isn't used here, is left out.
fn endings(state: &AppState, registry: &Registry, snapshot: &Snapshot) -> Vec<Ending> {
    let mut endings = Vec::new();
    let used = |saved: &&SavedAccount| {
        !saved.user_disabled
            && !saved.sign_in_ignored
            && !super::long_token::needs_no_sign_in(&saved.id)
    };
    for saved in registry.accounts.iter().filter(used) {
        let ends_at = snapshot
            .accounts
            .iter()
            .find(|found| found.provider == saved.provider && account_id(found) == saved.id)
            .and_then(|found| found.login_ends_at.as_deref())
            .and_then(parse);
        if let Some(ends_at) = ends_at {
            endings.push(Ending {
                what: What::SignIn,
                account_id: saved.id.clone(),
                name: saved.display_name(),
                ends_at,
                on_computers: false,
            });
        }
    }
    // Settings > Cloud Boxes, where a new token is made, shows only while Cloud Boxes is on.
    let boxes_on =
        crate::session_lifecycle::read_sidebar_settings(&state.paths).is_some_and(|settings| {
            settings.get("cloudBoxesEnabled").and_then(Value::as_bool) == Some(true)
        });
    for token in crate::cloud_boxes::long_token::tokens_end(&state.paths) {
        if !(token.on_computers || token.boxes && boxes_on) {
            continue;
        }
        let Some(saved) = registry
            .accounts
            .iter()
            .filter(|saved| !saved.user_disabled)
            .find(|saved| saved.id == token.account_id)
        else {
            continue;
        };
        endings.push(Ending {
            what: What::BoxToken,
            account_id: token.account_id,
            name: saved.display_name(),
            ends_at: token.ends_at,
            on_computers: token.on_computers,
        });
    }
    endings
}

/// Title and body. `together` is how many one-year sign-ins the row is about.
fn words(ending: &Ending, together: usize, now: DateTime<Utc>) -> (String, String) {
    let days = (ending.ends_at - now).num_days();
    let left = match days {
        0 => "within a day".to_string(),
        1 => "in 1 day".to_string(),
        days => format!("in {days} days"),
    };
    let day = crate::clock_text::moment(
        &ending.ends_at.with_timezone(&chrono::Local),
        "%a %-d %b, {time}",
    );
    match ending.what {
        What::SignIn => (
            format!("Claude sign-in ends {left}"),
            format!("Chats on this account stop working {day}. Sign in again before then in Settings › Accounts."),
        ),
        What::BoxToken if ending.on_computers => (
            if together > 1 {
                format!("{together} one-year Claude sign-ins end {left}")
            } else {
                format!("One-year Claude sign-in ends {left}")
            },
            format!("Approve again in Settings › Accounts before {day}, and all your computers are set for another year."),
        ),
        What::BoxToken => (
            format!("Cloud box token ends {left}"),
            format!("Claude on your cloud boxes stops working on this account {day}. Make a new token in Settings › Cloud Boxes."),
        ),
    }
}

/// One look, from the reset watcher's 5-minute pass. True when the bell changed.
pub(super) fn check(
    state: &AppState,
    db: &Connection,
    registry: &Registry,
    snapshot: &Snapshot,
    now: DateTime<Utc>,
) -> Result<bool, DomainStateError> {
    let mut said = read_said(db)?;
    let (fresh, over) = decide(&said, &endings(state, registry, snapshot), now);
    if fresh.is_empty() && over.is_empty() {
        return Ok(false);
    }
    let mut changed = false;
    for old in &over {
        if let Some(id) = old.notification_id.as_deref() {
            changed |= mark_notification_read(db, id)? > 0;
        }
    }
    said.retain(|said| !over.contains(said));
    // Approved one after the other, so they end together: one row for all of them.
    let (years, single): (Vec<Ending>, Vec<Ending>) =
        fresh.into_iter().partition(|ending| ending.on_computers);
    let rows = single
        .into_iter()
        .map(|ending| vec![ending])
        .chain((!years.is_empty()).then_some(years));
    for endings in rows {
        let ending = &endings[0];
        let in_cloud_boxes = ending.what == What::BoxToken && !ending.on_computers;
        let prefix = if in_cloud_boxes {
            BELL_BOX_TOKEN_PREFIX
        } else {
            BELL_SIGN_IN_PREFIX
        };
        let session_id = account_notification_session_id(&format!("{prefix}{}", ending.account_id));
        let (title, body) = words(ending, endings.len(), now);
        let names: Vec<&str> = endings.iter().map(|ending| ending.name.as_str()).collect();
        let row = insert_notification_feed_row(
            db,
            NewNotificationFeedRow {
                project_id: ACCOUNT_NOTIFICATION_PROJECT_ID.into(),
                session_id: session_id.clone(),
                kind: NOTIFICATION_FEED_KIND_CUSTOM,
                title: title.clone(),
                subtitle: format!("Claude · {}", names.join(", ")),
                body,
                agent_name: Some(Provider::Claude.id().into()),
                attention_event_id: None,
            },
        )?;
        let id = row["id"].as_str().map(str::to_string);
        if let Some(id) = id.as_deref() {
            changed = true;
            crate::push::announce_sign_in_ends(state, &title, &session_id, id, in_cloud_boxes);
        }
        for ending in endings {
            said.push(Said {
                what: ending.what,
                account_id: ending.account_id,
                ends_at: ending.ends_at,
                notification_id: id.clone(),
            });
        }
    }
    write_said(db, &said)?;
    Ok(changed)
}
