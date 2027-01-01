//! One look at the questions: asks about resets that now expire within 3 days, keeps the open ones
//! true, reminds once, and says what the user's answers allow.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Duration as Span, Utc};
use rusqlite::Connection;

use super::peers::PeerAsk;
use super::record::{self, parse_time, reset_key, Answer, Ask, AskedReset, PeerAnswer, Saved};
use super::words::{self, Shown};
use crate::accounts::{
    autopilot_reset,
    endpoint::account_id,
    model::{DiscoveredAccount, Provider, Registry, SavedAccount, Snapshot},
};
use crate::chief::ChiefRecord;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_needs_you::NeedsYouRecord;

/// How early the question comes, and the reminder when nothing was answered.
const ASK_BEFORE: Span = Span::days(3);
const REMIND_BEFORE: Span = Span::hours(24);
/// Resets of one provider that expire this soon after the first share its question.
const TOGETHER: Span = Span::hours(24);
/// With less time than this left the bell's red row says it instead.
const TOO_LATE: Span = Span::minutes(15);
/// A question is kept this long after its resets are gone, so the other computers hear its answer.
const KEEP_AFTER: Span = Span::days(1);
/// Another computer's answer outlives any reset it can be about.
const KEEP_PEER_ANSWER: Span = Span::days(7);

const WARN_SETTING: &str = "resetExpirySystemNotifications";

/// A reset with a yes, as it was asked about.
pub(in crate::accounts) struct AgreedTo {
    pub(in crate::accounts) account_id: String,
    pub(in crate::accounts) credit_id: String,
    pub(in crate::accounts) expires_at: DateTime<Utc>,
    pub(in crate::accounts) left: usize,
}

/// What the questions allow, by `reset_key`.
#[derive(Default)]
pub(in crate::accounts) struct Verdicts {
    /// The user said yes on this computer: this one uses it.
    pub(in crate::accounts) agreed: HashMap<String, AgreedTo>,
    /// Asked about, here or on another computer, so the bell's red row stays away.
    pub(in crate::accounts) asked: HashSet<String>,
    /// Asked about here: the Inbox says when it was used.
    pub(in crate::accounts) asked_here: HashSet<String>,
}

/// The newest answer about a reset, and whether it was given on this computer.
fn verdict(saved: &Saved, key: &str) -> Option<(Answer, bool)> {
    let here = saved
        .asks
        .iter()
        .filter(|ask| ask.has(key))
        .filter_map(|ask| Some((parse_time(ask.answered_at.as_deref()?)?, ask.answer?, true)));
    let there = saved
        .peers
        .iter()
        .filter(|peer| peer.key == key)
        .filter_map(|peer| Some((parse_time(&peer.answered_at)?, peer.answer, false)));
    here.chain(there)
        // Put away, or answered in words, says neither yes nor no.
        .filter(|(_, answer, _)| !matches!(answer, Answer::Dismissed | Answer::Words))
        .max_by_key(|(at, _, _)| *at)
        .map(|(_, answer, mine)| (answer, mine))
}

/// Read again right before a claim: the user may have taken the yes back since the pass began.
pub(in crate::accounts) fn still_agreed(db: &Connection, key: &str) -> bool {
    matches!(verdict(&record::read(db), key), Some((answer, true)) if answer.uses())
}

/// One of these resets was used: what is left of it then did not go to waste.
pub(in crate::accounts) fn note_used(db: &Connection, key: &str) {
    let _lock = record::lock();
    let mut saved = record::read(db);
    for ask in &mut saved.asks {
        for reset in ask.resets.iter_mut().filter(|reset| reset.key == key) {
            reset.left = reset.left.saturating_sub(1);
        }
    }
    let _ = record::write(db, &saved);
}

/// Takes the resets the user lets expire out of an account's reading, so neither Auto-redeem nor
/// Autopilot uses one. The usage panel's own Use still can: that is the user's click.
pub(in crate::accounts) fn without_refused(
    db: &Connection,
    saved_account: &SavedAccount,
    account: &mut DiscoveredAccount,
) {
    let Some(credits) = account.reset_credit_details.as_mut() else {
        return;
    };
    let saved = record::read(db);
    if saved.asks.is_empty() && saved.peers.is_empty() {
        return;
    }
    credits.retain(|credit| {
        let key = credit
            .expires_at
            .as_deref()
            .and_then(parse_time)
            .map(|expires| reset_key(saved_account, &credit.id, expires));
        !key.is_some_and(|key| matches!(verdict(&saved, &key), Some((Answer::Expire, _))))
    });
}

/// A reset that is there now, as the accounts' reading has it.
struct Live {
    provider: Provider,
    account_id: String,
    credit_id: String,
    account: String,
    key: String,
    expires: DateTime<Utc>,
    scope: Option<String>,
    requires_limit: bool,
    used_percent: Option<f64>,
    /// Worth a question now: not one for a single model that still has room.
    worth_asking: bool,
    left: usize,
}

struct Reading {
    live: Vec<Live>,
    /// Accounts whose resets could be read: a reset of theirs that is missing is gone.
    read: HashSet<String>,
}

fn reading(registry: &Registry, snapshot: &Snapshot, now: DateTime<Utc>) -> Reading {
    let mut live: Vec<Live> = Vec::new();
    let mut read = HashSet::new();
    for saved in &registry.accounts {
        let Some(found) = snapshot
            .accounts
            .iter()
            .find(|found| found.provider == saved.provider && account_id(found) == saved.id)
        else {
            continue;
        };
        let Some(credits) = &found.reset_credit_details else {
            continue;
        };
        read.insert(saved.id.clone());
        for credit in credits.iter().filter(|credit| !credit.paused) {
            let Some(expires) = credit.expires_at.as_deref().and_then(parse_time) else {
                continue;
            };
            if expires <= now {
                continue;
            }
            let key = reset_key(saved, &credit.id, expires);
            // A Claude grant with several left is listed once per reset.
            if let Some(same) = live
                .iter_mut()
                .find(|other| other.key == key && other.account_id == saved.id)
            {
                same.left += 1;
                continue;
            }
            live.push(Live {
                provider: saved.provider,
                account_id: saved.id.clone(),
                credit_id: credit.id.clone(),
                account: words::account_name(saved),
                key,
                expires,
                scope: credit.scope.clone(),
                requires_limit: credit.requires_limit,
                used_percent: words::used_percent(found, credit.scope.as_deref()),
                worth_asking: autopilot_reset::worth_suggesting(found, credit),
                left: 1,
            });
        }
    }
    Reading { live, read }
}

fn shown_of(ask: &Ask, reading: &Reading) -> Vec<Shown> {
    let mut shown: Vec<Shown> = ask
        .resets
        .iter()
        .filter(|reset| reset.left > 0)
        .filter_map(|reset| {
            let live = reading
                .live
                .iter()
                .find(|live| live.key == reset.key && live.account_id == reset.account_id)?;
            Some(Shown {
                account: live.account.clone(),
                used_percent: live.used_percent,
                scope: live.scope.clone(),
                requires_limit: live.requires_limit,
                left: reset.left,
                expires: live.expires,
            })
        })
        .collect();
    shown.sort_by(|a, b| (a.expires, &a.account).cmp(&(b.expires, &b.account)));
    shown
}

/// The resets of a question as its answer finds them.
pub(super) fn shown_now(
    ask: &Ask,
    registry: &Registry,
    snapshot: &Snapshot,
    now: DateTime<Utc>,
) -> Vec<Shown> {
    let mut shown = shown_of(ask, &reading(registry, snapshot, now));
    if shown.is_empty() {
        // The accounts can't be read right now: what was asked still names them.
        shown.extend(ask.resets.iter().filter_map(|reset| {
            let account = registry
                .accounts
                .iter()
                .find(|a| a.id == reset.account_id)?;
            Some(Shown {
                account: words::account_name(account),
                used_percent: None,
                scope: reset.scope.clone(),
                requires_limit: false,
                left: reset.left.max(1),
                expires: reset.expires()?,
            })
        }));
    }
    shown
}

struct Chat<'a> {
    state: &'a AppState,
    db: &'a Connection,
    repository: DomainRepository<'a>,
    /// Ghostex AI's current chat, when there is one.
    chief: Option<ChiefRecord>,
}

impl Chat<'_> {
    /// Files the question in Ghostex AI's current chat. `false` when it could not be.
    fn file(&self, ask: &mut Ask, shown: &[Shown]) -> bool {
        let Some(chief) = &self.chief else {
            return false;
        };
        let filed = crate::session_needs_you::add_ghostex_question(
            self.state,
            self.db,
            &self.repository,
            &chief.project_id,
            &chief.session_id,
            words::question(ask.provider, shown, ask.auto_redeem),
        );
        let Ok(tag) = filed else {
            return false;
        };
        ask.project_id = chief.project_id.clone();
        ask.session_id = chief.session_id.clone();
        ask.tag = tag;
        true
    }

    /// The bell, the sound and the phone's push, once for all questions this look asked or brought
    /// back: the bell keeps one row per chat.
    fn send_alerts(&self, saved: &mut Saved) {
        let mut due: Vec<(&mut Ask, String)> = saved
            .asks
            .iter_mut()
            .filter_map(|ask| ask.alert.take().map(|title| (ask, title)))
            .collect();
        let count = due.len();
        let last_day = due.iter().any(|(ask, _)| ask.reminded);
        let Some((first, title)) = due.first() else {
            return;
        };
        // "Warn before a banked usage reset expires" is off: the question waits in the Inbox alone.
        let wants_alerts = crate::session_lifecycle::read_sidebar_settings(&self.state.paths)
            .and_then(|settings| settings.get(WARN_SETTING)?.as_bool())
            != Some(false);
        let id = wants_alerts
            .then(|| {
                crate::notification_feed::notify_ghostex_questions(
                    self.state,
                    self.db,
                    &self.repository,
                    &(first.project_id.clone(), first.session_id.clone()),
                    &first.tag,
                    title,
                    count,
                    last_day,
                )
            })
            .flatten();
        let mut last = Vec::new();
        for (ask, _) in &mut due {
            last.push(std::mem::replace(&mut ask.notification_id, id.clone()));
        }
        for alert in last {
            super::answer::quiet_alert(self.state, self.db, saved, alert);
        }
    }

    fn withdraw(&self, ask: &Ask) {
        let _ = crate::session_needs_you::drop_ghostex_item(
            self.state,
            self.db,
            &self.repository,
            &ask.project_id,
            &ask.session_id,
            &ask.tag,
        );
    }

    /// `Some(snoozed)` while the question waits in its chat.
    fn open(&self, ask: &Ask) -> Option<bool> {
        let session = self
            .repository
            .get_session(&ask.project_id, &ask.session_id)
            .ok()??;
        NeedsYouRecord::of(&session)
            .open
            .iter()
            .find(|item| item.tag.eq_ignore_ascii_case(&ask.tag))
            .map(|item| crate::session_needs_you::is_snooze_active(item.snoozed_until.as_deref()))
    }
}

/// Takes over what the other computers said. Gives the resets with an unanswered question there,
/// with the first of those computers by id.
fn hear(saved: &mut Saved, peers: &[PeerAsk], now: DateTime<Utc>) -> HashMap<String, String> {
    let mut open: HashMap<String, String> = HashMap::new();
    for ask in peers {
        for key in &ask.keys {
            saved
                .peers
                .retain(|kept| !(kept.server_id == ask.server_id && kept.key == *key));
            match (ask.answer, &ask.answered_at) {
                (Some(answer), Some(at)) => saved.peers.push(PeerAnswer {
                    server_id: ask.server_id.clone(),
                    key: key.clone(),
                    answer,
                    answered_at: at.clone(),
                }),
                _ => {
                    let first = open.entry(key.clone()).or_insert(ask.server_id.clone());
                    if ask.server_id < *first {
                        *first = ask.server_id.clone();
                    }
                }
            }
        }
    }
    saved
        .peers
        .retain(|peer| parse_time(&peer.answered_at).is_some_and(|at| now - at < KEEP_PEER_ANSWER));
    open
}

/// Whether another computer has this question: answered there, or open there and that one keeps it.
fn is_elsewhere(saved: &Saved, open: &HashMap<String, String>, own_id: &str, key: &str) -> bool {
    saved.peers.iter().any(|peer| peer.key == key)
        || open.get(key).is_some_and(|server| server.as_str() < own_id)
}

/// BLOCKING. `write` false reads what the questions allow now and changes nothing.
#[allow(clippy::too_many_arguments)]
pub(in crate::accounts) fn run(
    state: &AppState,
    db: &Connection,
    registry: &Registry,
    snapshot: &Snapshot,
    now: DateTime<Utc>,
    auto_redeem: impl Fn(Provider) -> bool,
    peers: &[PeerAsk],
    write: bool,
) -> Result<Verdicts, DomainStateError> {
    let _lock = record::lock();
    let mut saved = record::read(db);
    let open_there = hear(&mut saved, peers, now);
    let reading = reading(registry, snapshot, now);
    if write {
        let chat = Chat {
            state,
            db,
            repository: DomainRepository::new(db, &state.metadata.server_id),
            chief: crate::chief::open_record(state, db),
        };
        let own_id = state.metadata.server_id.as_str();
        let before = serde_json::to_string(&saved).unwrap_or_default();
        keep_asks(
            &chat,
            &mut saved,
            &reading,
            &open_there,
            own_id,
            now,
            &auto_redeem,
        );
        ask_new(&chat, &mut saved, &reading, &open_there, now, &auto_redeem);
        chat.send_alerts(&mut saved);
        if serde_json::to_string(&saved).unwrap_or_default() != before || !peers.is_empty() {
            record::write(db, &saved)?;
        }
    }
    let mut verdicts = Verdicts::default();
    verdicts.asked.extend(open_there.into_keys());
    for peer in &saved.peers {
        // The computer that got the yes uses the reset. While it is away in the last day, this one
        // warns in the bell.
        let away = peer.answer.uses()
            && !peers.iter().any(|ask| ask.server_id == peer.server_id)
            && reading
                .live
                .iter()
                .any(|live| live.key == peer.key && live.expires - now <= REMIND_BEFORE);
        if !away {
            verdicts.asked.insert(peer.key.clone());
        }
    }
    for ask in &saved.asks {
        // "No thanks" leaned on Auto-redeem: with it off since, the bell warns again.
        let told = ask.answer != Some(Answer::NoWork) || auto_redeem(ask.provider);
        for reset in &ask.resets {
            if told {
                verdicts.asked.insert(reset.key.clone());
            }
            verdicts.asked_here.insert(reset.key.clone());
            // Whatever `left` says: one reading without the reset must not lose the yes. The
            // watcher only uses resets that are in the account's reading.
            if matches!(verdict(&saved, &reset.key), Some((answer, true)) if answer.uses()) {
                if let Some(expires_at) = reset.expires() {
                    verdicts.agreed.insert(
                        reset.key.clone(),
                        AgreedTo {
                            account_id: reset.account_id.clone(),
                            credit_id: reset.credit_id.clone(),
                            expires_at,
                            left: reset.left,
                        },
                    );
                }
            }
        }
    }
    Ok(verdicts)
}

/// Every question already asked: its resets as they are now, and whether it still has to wait.
fn keep_asks(
    chat: &Chat<'_>,
    saved: &mut Saved,
    reading: &Reading,
    open_there: &HashMap<String, String>,
    own_id: &str,
    now: DateTime<Utc>,
    auto_redeem: &impl Fn(Provider) -> bool,
) {
    let mut asks = std::mem::take(&mut saved.asks);
    asks.retain(|ask| {
        ask.resets
            .iter()
            .filter_map(AskedReset::expires)
            .max()
            .is_some_and(|last| now - last < KEEP_AFTER)
    });
    let mut kept = Vec::new();
    let mut withdrawn = Vec::new();
    let mut lapsed: BTreeMap<Provider, Vec<String>> = BTreeMap::new();
    for mut ask in asks {
        for reset in &mut ask.resets {
            if reset.expires().is_none_or(|expires| expires <= now) {
                if reset.left > 0 && ask.answer.is_some_and(Answer::uses) {
                    lapsed
                        .entry(ask.provider)
                        .or_default()
                        .push(reset.account_id.clone());
                }
                reset.left = 0;
            } else if reading.read.contains(&reset.account_id) {
                let there = reading
                    .live
                    .iter()
                    .find(|live| live.key == reset.key && live.account_id == reset.account_id)
                    .map_or(0, |live| live.left);
                // Never more than the user was asked about.
                reset.left = reset.left.min(there);
            }
        }
        if !ask.waits() {
            kept.push(ask);
            continue;
        }
        let there: Vec<&AskedReset> = ask.resets.iter().filter(|reset| reset.left > 0).collect();
        if there.is_empty() {
            // Used or expired: nothing is left to answer.
            chat.withdraw(&ask);
            withdrawn.push(ask.notification_id);
            continue;
        }
        if there
            .iter()
            .all(|reset| is_elsewhere(saved, open_there, own_id, &reset.key))
        {
            // Another computer asks it. Kept, so it comes back without a second alert when that
            // one goes away.
            if chat.open(&ask).is_some() {
                chat.withdraw(&ask);
            }
            withdrawn.push(ask.notification_id.take());
            kept.push(ask);
            continue;
        }
        let shown = shown_of(&ask, reading);
        // The account could not be read this time: the question stays as it is.
        if words::count(&shown) != there.iter().map(|reset| reset.left).sum::<usize>() {
            kept.push(ask);
            continue;
        }
        let open = chat.open(&ask);
        let remind = !ask.reminded
            && ask
                .soonest()
                .is_some_and(|expires| expires - now <= REMIND_BEFORE);
        let moved = chat.chief.as_ref().is_some_and(|chief| {
            (&chief.project_id, &chief.session_id) != (&ask.project_id, &ask.session_id)
        });
        let auto_now = auto_redeem(ask.provider);
        // Ghostex AI's new chat, or Auto-redeem turned on or off since: the question that is still
        // open is asked there, in its new words.
        let again = open.is_some() && (moved || auto_now != ask.auto_redeem);
        // A typed reply closes the question until the reminder, and no longer after it.
        let gone = open.is_none() && (ask.answer.is_none() || remind || ask.reminded);
        if again || gone {
            let last = ask.clone();
            ask.auto_redeem = auto_now;
            if chat.file(&mut ask, &shown) {
                let _ = crate::session_needs_you::drop_ghostex_item(
                    chat.state,
                    chat.db,
                    &chat.repository,
                    &last.project_id,
                    &last.session_id,
                    &last.tag,
                );
                ask.answer = None;
                ask.answered_at = None;
            } else if open.is_some() {
                ask = last;
            } else {
                // Nowhere to ask it: the bell warns instead.
                withdrawn.push(last.notification_id);
                continue;
            }
        } else if open.is_some() {
            let question = words::question(ask.provider, &shown, ask.auto_redeem);
            let _ = crate::session_needs_you::update_ghostex_item(
                chat.state,
                chat.db,
                &chat.repository,
                &ask.project_id,
                &ask.session_id,
                &ask.tag,
                &question.title,
                &question.detail,
            );
        }
        if remind {
            ask.reminded = true;
            // A question the user snoozed comes back by itself.
            if open != Some(true) && chat.open(&ask).is_some() {
                ask.alert = Some(words::title(ask.provider, &shown));
            }
        }
        kept.push(ask);
    }
    saved.asks = kept;
    for alert in withdrawn {
        super::answer::quiet_alert(chat.state, chat.db, saved, alert);
    }
    for (provider, accounts) in lapsed {
        words::post_unused(chat.state, chat.db, provider, &accounts);
    }
}

/// One question per provider for the resets that now expire within 3 days, with those that expire
/// up to a day after the first. A reset for one model joins once that model's limit has run out.
fn ask_new(
    chat: &Chat<'_>,
    saved: &mut Saved,
    reading: &Reading,
    open_there: &HashMap<String, String>,
    now: DateTime<Utc>,
    auto_redeem: &impl Fn(Provider) -> bool,
) {
    if chat.chief.is_none() {
        return;
    }
    let mut waiting: BTreeMap<Provider, Vec<&Live>> = BTreeMap::new();
    for live in &reading.live {
        if live.worth_asking
            && live.expires - now > TOO_LATE
            && !saved.asks.iter().any(|ask| ask.has(&live.key))
            && !saved.peers.iter().any(|peer| peer.key == live.key)
            && !open_there.contains_key(&live.key)
        {
            waiting.entry(live.provider).or_default().push(live);
        }
    }
    for (provider, live) in waiting {
        let Some(first) = live.iter().map(|live| live.expires).min() else {
            continue;
        };
        if first - now > ASK_BEFORE {
            continue;
        }
        let mut ask = Ask {
            provider,
            project_id: String::new(),
            session_id: String::new(),
            tag: String::new(),
            auto_redeem: auto_redeem(provider),
            resets: live
                .iter()
                .filter(|live| live.expires - first <= TOGETHER)
                .map(|live| AskedReset {
                    key: live.key.clone(),
                    account_id: live.account_id.clone(),
                    credit_id: live.credit_id.clone(),
                    expires_at: live.expires.to_rfc3339(),
                    scope: live.scope.clone(),
                    left: live.left,
                })
                .collect(),
            asked_at: now.to_rfc3339(),
            reminded: first - now <= REMIND_BEFORE,
            notification_id: None,
            alert: None,
            answer: None,
            answered_at: None,
        };
        let shown = shown_of(&ask, reading);
        if chat.file(&mut ask, &shown) {
            ask.alert = Some(words::title(provider, &shown));
            saved.asks.push(ask);
        }
    }
}
