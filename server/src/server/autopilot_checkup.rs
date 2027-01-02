//! Autopilot's supervisor check-up: every few minutes (Settings > Autopilot "Supervisor
//! check-up", 10 by default) Ghostex's own code looks for covered sessions that seem stuck or off
//! track in ways the rules (autopilot_runtime.rs) don't settle. Only when it finds one does it hand
//! them to the supervisor (autopilot_judge.rs), which nudges or heals them through
//! `ghostex autopilot decide`; with none, nothing wakes and no tokens are spent.
//!
//! CDXC:Autopilot 2026-11-18 DECISION:
//! User: "I wanna wake it up programmatically only when it needs to actually review something, not just all the time. also maybe we can actually run it every 10 mins or something based on a setting so it can nudge threads that need nudging that code doesn't catch or heal them". What counts, all read from what Ghostex already has (no agent call): the rules left it for the user (still silent after an interrupt and a reload, or at a rule's hourly cap); Autopilot told it to carry on and it wrote nothing since; Autopilot's log shows two or more failures for it in the last hour; it said the same thing three times in a row (looping on one error); or it ended its turn saying it waits on something while nothing runs, for longer than a check-up. A session is handed at most twice an hour (`Kind::Checkup`'s cap in autopilot_runtime.rs); only failures after the supervisor's last decision count. Nothing found is not logged: the log keeps only what Autopilot did.
//!
//! CDXC:Autopilot 2026-12-29 DECISION:
//! User, picking "All three, in phases" for the supervisor's redesign, whose first phase says "Remember every look. The supervisor gets a new "it's fine" answer. A session it has looked at stays quiet until something about it changes": a session it called fine or left for the user is not handed again until the session writes something or Autopilot's rules try or give up on something there, however long that takes. Before, a look was forgotten after an hour, just when the supervisor's prompt cache runs out too, so an unchanged session kept causing the most expensive kind of wake. A message, an answer or a reload should move a session, so one that stays silent after it may still come back after the hour.
//! SEE-ALSO: server/src/autopilot/config.rs (`checkup_minutes`), server/src/autopilot/notes.rs (the playbook's check-up section).

use super::*;

use crate::coordinators::{IdleWaitReason, SessionKey};
use crate::session_chat::{SessionChatBlock, SessionChatRole};
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;

/// Messages read back for a session's newest words.
const TAIL_MESSAGES: usize = 24;
/// The same words this many times in a row count as a loop.
const LOOP_REPEATS: usize = 3;
/// Failures in Autopilot's log for one session within the hour that count.
const FAILURES: usize = 2;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// A background job that runs this long after the session's last words gets a look.
const LONG_JOB_MS: i64 = 6 * HOUR_MS;

/// What the rules already know about one covered session.
pub(super) struct Look<'a> {
    pub session: &'a Value,
    pub gate: &'a mut SessionChatTranscriptGate,
    pub idle_path: &'a mut crate::coordinators::ThreadTranscriptPath,
    /// When the rules left it for the user after an interrupt and a reload.
    pub parked_at: Option<i64>,
    /// The rule that reached its hourly cap on it (its words), when that last held an action back,
    /// and whether the cap still holds.
    pub capped: Option<(&'static str, i64, bool)>,
    /// When Autopilot last told it to carry on.
    pub carried_on_at: Option<i64>,
    /// When telling it to carry on last failed, with no later try that worked.
    /// `true`: an open question or approval refused it.
    pub carry_on_failed: Option<(i64, bool)>,
    /// When the background job it waits on was last seen running.
    pub job_ran_at: Option<i64>,
    /// What the supervisor's last look came to.
    pub watched: Option<&'a crate::autopilot::Watched>,
}

/// What Autopilot's log says about one session in the last hour.
#[derive(Clone, Copy, Default)]
pub(super) struct History {
    /// Failed tries since the supervisor last looked at it.
    pub failures: usize,
    /// When the newest of them was.
    pub failed_at: Option<i64>,
    /// When the supervisor last decided on it, in the last hour.
    pub judged_at: Option<i64>,
    /// When it last called it fine or left it for the user, with nothing decided since.
    pub settled_at: Option<i64>,
    /// When starting its ended chat again failed, which the rules try only once.
    pub restart_failed_at: Option<i64>,
}

/// What Autopilot's log says by session: tries and decisions of the last hour, and the supervisor's
/// newest look while that settled it.
pub(super) fn recent_history(state: &AppState, now: i64) -> HashMap<SessionKey, History> {
    use crate::autopilot::Outcome;
    let mut history: HashMap<SessionKey, History> = HashMap::new();
    let mut looked: HashSet<SessionKey> = HashSet::new();
    // Newest first: failures count until the supervisor's newest decision.
    for entry in crate::autopilot::read_log(&state.paths, usize::MAX) {
        let supervisor = entry.rule == "supervisor";
        if entry.session_id.is_empty() || !(supervisor || entry.outcome == Outcome::Failed) {
            continue;
        }
        let Some(at) = chrono::DateTime::parse_from_rfc3339(&entry.at)
            .ok()
            .map(|at| at.timestamp_millis())
        else {
            continue;
        };
        let recent = now - at < HOUR_MS;
        let key = (entry.project_id.clone(), entry.session_id.clone());
        let newest_look = supervisor && looked.insert(key.clone());
        let settled = newest_look && matches!(entry.outcome, Outcome::Fine | Outcome::Parked);
        if !recent && !settled {
            continue;
        }
        let seen = history.entry(key).or_default();
        if settled {
            seen.settled_at = Some(at);
        }
        if recent && supervisor {
            seen.judged_at = seen.judged_at.or(Some(at));
        } else if recent && seen.judged_at.is_none() {
            seen.failures += 1;
            seen.failed_at = seen.failed_at.or(Some(at));
            if entry.rule == "ended" {
                seen.restart_failed_at = seen.restart_failed_at.or(Some(at));
            }
        }
    }
    history
}

/// BLOCKING (its transcript tail). Why this session needs the supervisor's look, and what
/// Ghostex saw, or `None` when it looks fine.
pub(super) fn look(
    look: Look<'_>,
    history: History,
    period_ms: i64,
    now: i64,
    now_iso: &str,
) -> Option<(String, String)> {
    let working = crate::presentation::presentation_activity(look.session, now_iso) == "working";
    let newest = look
        .gate
        .tail(look.session, TAIL_MESSAGES)
        .and_then(|tail| {
            tail.messages
                .iter()
                .filter(|message| message.role == SessionChatRole::Assistant)
                .filter_map(|message| message.timestamp)
                .max()
        });
    // The supervisor already looked at it: again only once something changed since, or at the time
    // it named.
    let mut waited_for = None;
    if let Some(looked_at) = history.settled_at.max(history.judged_at) {
        // What the rules did or gave up on counts too: a session called fine while its command ran
        // may hang after that without writing a word.
        let rules_since = [
            look.carried_on_at,
            look.carry_on_failed.map(|(at, _)| at),
            look.parked_at,
            look.capped.map(|(_, at, _)| at),
            history.failed_at.filter(|_| history.failures >= FAILURES),
            history.restart_failed_at,
        ]
        .into_iter()
        .flatten()
        .any(|at| at > looked_at);
        let wrote_since = match newest {
            Some(newest) => newest > looked_at,
            // Its words can't be dated, so a change can't be seen: the look holds for the hour.
            None => history.judged_at.is_none(),
        };
        if !rules_since && !wrote_since {
            // The record is written right after the decision is logged, never before it.
            waited_for = look.watched.filter(|watched| {
                watched.at_ms >= looked_at && watched.look_again_ms.is_some_and(|at| now >= at)
            });
            waited_for?;
        }
    }
    let failures = history.failures;
    let silent_since = |at: i64| newest.is_none_or(|newest| newest <= at);
    if look.parked_at.is_some_and(silent_since) {
        return Some(why(
            "It is still silent after Autopilot interrupted and reloaded it.",
            look.gate,
            look.session,
        ));
    }
    if let Some((rule, ..)) = look
        .capped
        .filter(|(_, at, holds)| *holds || silent_since(*at))
    {
        return Some(why(
            &format!("Autopilot reached its hourly limit for {rule} on it."),
            look.gate,
            look.session,
        ));
    }
    if history.restart_failed_at.is_some() {
        return Some(why(
            "Its chat ended, and starting it again failed.",
            look.gate,
            look.session,
        ));
    }
    if failures >= FAILURES {
        return Some(why(
            &format!("Autopilot's last {failures} tries on it in the past hour failed."),
            look.gate,
            look.session,
        ));
    }
    let tail = look.gate.tail(look.session, TAIL_MESSAGES)?.clone();
    let words: Vec<(String, Option<i64>)> = tail
        .messages
        .iter()
        .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
        .map(|message| (text_of(&message.blocks), message.timestamp))
        .filter(|(text, _)| !text.is_empty())
        .collect();
    let newest_words = words.iter().filter_map(|(_, at)| *at).max();
    // Told to carry on, or that failed, and nothing written since, a whole check-up later.
    if !working {
        // An open card waits for the user first: such a session gets an hour.
        let hour = crate::coordinators::test_scaled(HOUR_MS);
        let last_try = match look.carry_on_failed {
            Some((at, true)) => Some((
                at,
                period_ms.max(hour),
                "couldn't tell it to carry on, because a question or approval was open,",
            )),
            Some((at, false)) => {
                Some((at, period_ms, "tried to tell it to carry on, which failed,"))
            }
            None => look
                .carried_on_at
                .map(|at| (at, period_ms, "told it to carry on")),
        };
        if let Some((at, wait_ms, tried)) = last_try {
            if now - at >= wait_ms && newest_words.is_none_or(|newest| newest <= at) {
                return Some(why(
                    &format!(
                        "Autopilot {tried} {} ago and it hasn't written anything since.",
                        minutes(now - at)
                    ),
                    look.gate,
                    look.session,
                ));
            }
        }
    }
    // The same words, three times running: an agent looping on one error. An agent out of usage
    // answers every message with the same notice, and no look can change that.
    let repeated = tail
        .messages
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
        .filter(|message| !text_of(&message.blocks).is_empty())
        .take(LOOP_REPEATS)
        .take_while(|message| message.api_error.as_deref() != Some("rate_limit"))
        .map(|message| normalized(&text_of(&message.blocks)))
        .collect::<Vec<_>>();
    if repeated.len() == LOOP_REPEATS
        && repeated
            .iter()
            .all(|text| text.len() >= 20 && *text == repeated[0])
    {
        return Some(why(
            &format!("It said the same thing {LOOP_REPEATS} times in a row, so it looks stuck in a loop."),
            look.gate,
            look.session,
        ));
    }
    // "I wait on …" with nothing running, for longer than a check-up after the rules' own reminder
    // was due: that one comes an idle round after its words or its job's end.
    if let Some(said_at) = newest_words.filter(|_| !working) {
        let last = words.last().map(|(text, _)| text.as_str());
        let waits_since = said_at.max(look.job_ran_at.unwrap_or(said_at));
        let quiet = now - waits_since >= period_ms + crate::coordinators::idle_round_ms();
        // A job that never ends holds the session for good, and no rule ends it.
        let long = now - said_at >= crate::coordinators::test_scaled(LONG_JOB_MS);
        if quiet || long {
            let reason =
                crate::coordinators::session_idle_reason(look.session, last, false, look.idle_path);
            if quiet && reason == Some(IdleWaitReason::SaidWaiting) {
                return Some(why(
                    &format!(
                        "It said it waits on something {} ago, and nothing of it is running.",
                        minutes(now - said_at)
                    ),
                    look.gate,
                    look.session,
                ));
            }
            if long && reason == Some(IdleWaitReason::JobRunning) {
                return Some(why(
                    &format!(
                        "Its background job still runs, {} after its last words.",
                        minutes(now - said_at)
                    ),
                    look.gate,
                    look.session,
                ));
            }
        }
    }
    let watched = waited_for?;
    let (reason, last) = why(
        &format!(
            "You said {} ago to look again now, and nothing changed since.",
            minutes(now - watched.at_ms)
        ),
        look.gate,
        look.session,
    );
    let noted = super::autopilot_judge::quoted("You noted then", &watched.note);
    Some((reason, format!("{noted}\n\n{last}")))
}

/// The reason with the session's last words as the detail.
fn why(reason: &str, gate: &mut SessionChatTranscriptGate, session: &Value) -> (String, String) {
    let last = gate
        .tail(session, TAIL_MESSAGES)
        .and_then(|tail| {
            tail.messages
                .iter()
                .rev()
                .find(|message| message.role == SessionChatRole::Assistant)
                .map(|message| text_of(&message.blocks))
        })
        .filter(|text| !text.is_empty())
        .map(|text| {
            let short: String = text.chars().take(600).collect();
            format!("Its last words: \"{short}\"")
        })
        .unwrap_or_else(|| "It has written nothing Ghostex can read.".to_string());
    (format!("Check-up: {reason}"), last)
}

fn text_of(blocks: &[SessionChatBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .chars()
        .take(160)
        .collect()
}

fn minutes(ms: i64) -> String {
    match (ms / 60_000).max(1) {
        1 => "1 minute".to_string(),
        n if n >= 120 => format!("{} hours", n / 60),
        n => format!("{n} minutes"),
    }
}
