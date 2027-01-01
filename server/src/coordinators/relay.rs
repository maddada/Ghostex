//! A thread's approval card, relayed to its coordinator's chat: the user answers it there and
//! Ghostex answers the thread's real card with exactly what they picked.
//!
//! CDXC:Coordinators 2026-11-05 DECISION:
//! User: "can we also please bring up those blocks on the sub threads so i answer them here in the coordinator and u pick whatever i picked here instead of having to switch there??". From the design page (issues-1027/relay-thread-approvals) they picked all three places (Q1291 "let's do A B C pls"): under the thread's "waiting for an answer" report, in a pill above the chat box (called Needs you since 2026-12-05), and on the board's Needs you row (Q1297), for Connectors cards, Claude Code and Codex permission prompts and folder trust (Q1294), with Always allow allowed and its scope in the tooltip (Q1295). A thread waiting on one of those carries its card (`relay` on its panel row, then the summary's `approvals`), built from the same stored prompt or screen notice its own chat draws, so the coordinator's copy has the thread's own buttons and sends the thread's own answers. Only the user's click in a chat sends one: the CLI refuses an answer that names `relayedFrom` (ghostex_cli/rpc.rs), and the coordinator agent is told never to answer it. The answer is applied only while the card it was picked on is still the thread's (`relayKey`), on top of the guards the thread's own card has, and the thread's chat then shows "Approved from <coordinator>". A card that ends keeps its outcome for 24 hours (Q1293: "Answered in the thread", expired, or moved on), so a report that arrives late reads as settled; since 2026-12-04 that is also how long an answered one stays in the dock's Recent drawer (user, Q413: "24 hours", approvals kept as long as the rest; was two hours).
//!
//! CDXC:Coordinators 2026-12-05 DECISION:
//! User (Q478 on the coordinator dots page): "switch account/wait needs to be on main coordinator also / same for the others / show them as pings on main coordinator and they apply on the workers / user shouldn't ever need to jump to worker". This widens Q1294 from approvals to every screen a thread waits on: the account card when a limit is hit (`account`), a sign-in (`signIn`), a dialog Ghostex reads row by row (`dialog`) and a screen it cannot read, answered with keys (`screen`), each with the thread's own card's buttons and the same checks. Not answered from the coordinator, because the thread's own chat cannot answer them either: an OMP approval that only shows in its terminal (its keys are refused, CDXC:SessionChat 2026-11-25), whose card has only Open terminal (Q503, gx-chat-core extras/relayed_approvals.rs), and threads on another computer (`track_approvals`; Q504: their own change next).
//!
//! CDXC:Autopilot 2026-11-07 DECISION:
//! The user changed the rule above for Autopilot. Asked whether Autopilot may answer approval cards, they said "yes if it's enabled in the page". So Settings > Autopilot has "Answer approval cards", off by default; while it is on and Autopilot covers the session, Ghostex itself (gxserver's watcher, server/src/server/autopilot_answers.rs) answers the thread's own card, within the tier and never across a hard limit the user left off, and logs it. Agents still never answer one: the CLI keeps refusing an agent's answer to a relayed card, and the supervisor agent can only answer questions through `ghostex autopilot decide`. While the toggle is off, the user's click stays the only way.
//! SEE-ALSO: server/src/coordinators/panel.rs (rows and summary), server/src/session_chat_send/answer_http.rs (the relayed lane), server/src/server/coordinator_runtime/ (the report re-check), packages/gx-chat-core/src/extras/relayed_approvals.rs (the card).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{json, Map, Value};

use super::records::SessionKey;
use super::state::{asked_card_text, TurnAfterCard};
use crate::agents::session_chat_prompt_setting;
use crate::connectors::{
    connector_card_label_of, connector_card_labels, connector_card_outcome, ConnectorCardAnswer,
};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::session_chat_interactive::{
    parse_stored_session_chat_prompt, SessionChatInteractivePrompt,
};
use crate::session_chat_notice::{
    SESSION_CHAT_NOTICE_EMPRYO_SIGN_IN, SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
    SESSION_CHAT_NOTICE_USAGE_LIMIT,
};
use crate::session_chat_send::over_approvals;

/// How long an ended card stays in the coordinator's chat with its outcome, and in the dock's
/// Recent drawer (gx-chat-core extras/recent_answers.rs `RECENT_KEPT_MS`).
const SETTLED_KEEP_MS: i64 = 24 * 60 * 60 * 1000;
/// Ended cards kept per thread.
const SETTLED_PER_THREAD: usize = 3;
/// How long the thread's chat shows "Approved from <coordinator>".
const AUDIT_SHOW_MS: i64 = 12 * 60 * 60 * 1000;
/// Audit lines kept per thread.
const AUDIT_PER_THREAD: usize = 10;
const AUDIT_FILE: &str = "coordinator-relayed-answers.json";

/// The answer kinds a relayed card sends: a Connectors card's pick, a hook approval's Allow or
/// Deny, a permission prompt's or folder-trust question's row (plain or in a live dialog), and
/// Trust and Remember; since 2026-12-05 also an account wait's choices, a sign-in's or an exited
/// agent's restart, and a key for a screen Ghostex cannot read row by row. Each goes through the
/// same checks as on the thread's own card (answer_http.rs), with the caller who clicked.
const RELAYED_KINDS: [&str; 15] = [
    "question",
    "approval",
    "terminalChoice",
    "terminalDialog",
    "trustAndRemember",
    "acknowledgeLimitWait",
    "stopRecovery",
    "resumeRecovery",
    "continueWithModel",
    "accountUse",
    "accountTurnOn",
    "restartAgent",
    "terminalKey",
    // Switch to the other agent (`switch_agent_offer`): stops the wait like Stop, then asks the
    // coordinator to carry the work on (session_chat_send/answer_http.rs).
    "switchAgent",
    crate::session_snoozed_waits::SNOOZE_WAIT_KIND,
];

/// The answers that leave the card open: a key pressed on a screen Ghostex cannot read (the next
/// key goes to the same screen), turning on an account (the card then offers it) and a snooze,
/// which only quiets the thread's dots (session_snoozed_waits.rs). They mark no
/// card answered and write no audit line; the card ends when the thread's screen moves on.
const NON_FINAL_KINDS: [&str; 3] = [
    "terminalKey",
    "accountTurnOn",
    crate::session_snoozed_waits::SNOOZE_WAIT_KIND,
];

/// Whether this is a snooze (or its end) of a thread's wait that has no card to name, such as a
/// secret: it answers nothing, so it needs none.
fn snoozes_without_card(kind: &str, key: &str) -> bool {
    kind == crate::session_snoozed_waits::SNOOZE_WAIT_KIND && key == NO_CARD_KEY
}

/// The `key` a snooze names when the thread's row carries no card.
const NO_CARD_KEY: &str = "wait";

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(super) fn short_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
        .chars()
        .take(16)
        .collect()
}

/// [`relay_card`] as a chat draws it: an approval also says which level asked, for its reason line
/// and "Stop asking in that chat" (stop_asking/). Reads this computer's settings. BLOCKING.
pub fn relay_card_to_show(session: &Value) -> Option<Value> {
    let card = relay_card(session)?;
    // A test's sessions belong to no home folder: this would read the real one.
    if cfg!(test) {
        return Some(card);
    }
    Some(with_why(
        &crate::paths::get_gxserver_paths(None),
        session,
        card,
    ))
}

/// The `card` of `session` with that reason. BLOCKING.
pub(super) fn with_why(
    paths: &crate::paths::GxserverPaths,
    session: &Value,
    mut card: Value,
) -> Value {
    let why = card["prompt"].is_object().then(|| {
        let stored = session_chat_prompt_setting(session)?;
        let prompt = parse_stored_session_chat_prompt(&stored)?;
        Some((
            crate::stop_asking::why_of(paths, session, &prompt),
            crate::server::plain_prompt(paths, session, &prompt),
        ))
    });
    if let Some((why, plain)) = why.flatten() {
        if let Some(why) = why {
            card["prompt"]["why"] = json!(why);
        }
        if let Some(plain) = plain {
            card["prompt"]["plain"] = json!(plain);
        }
    }
    card
}

/// The card a waiting thread relays: a Connectors card, a hook approval (with the permission
/// prompt its screen shows, when the chat read one), a permission prompt read off the screen, or
/// a folder-trust question. `None` for anything else, which stays the coordinator's to answer.
///
/// The key names this one card: the stored prompt while there is one, so a screen reading coming
/// and going does not make it a new card; the notice's `detectedAt` otherwise, which is new for
/// every new prompt on the screen.
pub fn relay_card(session: &Value) -> Option<Value> {
    // A terminal asks one thing at a time, and an answer goes to that: a request its agent made at
    // the same time waits its turn.
    let stored_text =
        asked_card_text(session).filter(|_| !super::state::screen_asks_another(session));
    let stored = stored_text
        .as_deref()
        .and_then(parse_stored_session_chat_prompt);
    let notice = super::state::screen_wait_notice(session);
    let notice_kind = notice
        .as_ref()
        .and_then(|notice| notice.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // OMP's card for an approval it leaves to the terminal (a dialog that does not show what it
    // asks, a bash command that shows no unique request): relayed like a permission prompt, so the
    // coordinator's card says to answer in the terminal, with no Allow or Deny, which gxserver
    // would refuse.
    let terminal_only_omp = notice_kind == "ompInputBlocked"
        && notice
            .as_ref()
            .and_then(|notice| notice.get("title"))
            .and_then(Value::as_str)
            == Some(crate::session_chat_omp_blocking::OMP_TOOL_APPROVAL_TITLE);
    // A coordinator's chat finds the card an answer is for by its key alone, and two threads can ask
    // for the same command at the same time: without the thread, Allow on the second one's card ran
    // the first one's.
    let (project, session_id) = super::state::session_key(session);
    let key_of_thread = |asks: &str| short_hash(&format!("{project}:{session_id}:{asks}"));
    let (kind, key) = match &stored {
        // Its summary is being written: nothing to answer.
        Some(_) if crate::model_switch_question::writes_summary(session) => return None,
        Some(prompt) if is_users_card(prompt) => (
            "connector",
            key_of_thread(stored_text.as_deref().unwrap_or_default()),
        ),
        Some(SessionChatInteractivePrompt::Approval { .. }) => (
            "permission",
            key_of_thread(stored_text.as_deref().unwrap_or_default()),
        ),
        _ => {
            let Some(shown) = notice.as_ref() else {
                return None;
            };
            let kind = match notice_kind.as_str() {
                "permissionPrompt" => "permission",
                "trustPrompt" => "trust",
                "ompInputBlocked" if terminal_only_omp => "permission",
                // A limit the thread waits out by itself (Wait picked, a reset it waits for, a
                // provider that retries) has nothing left to answer.
                SESSION_CHAT_NOTICE_USAGE_LIMIT if limit_waits_by_itself(shown) => return None,
                SESSION_CHAT_NOTICE_USAGE_LIMIT => "account",
                SESSION_CHAT_NOTICE_LOGIN_EXPIRED | SESSION_CHAT_NOTICE_EMPRYO_SIGN_IN => "signIn",
                // OMP's other screens refuse keys from any chat (answer_http.rs); its own card
                // only opens the terminal.
                "ompInputBlocked" => return None,
                _ if shown["passthrough"] == true => "screen",
                // Only a screen whose card has rows or keys to send; an exited agent, a failed
                // send or a notice whose card only opens the terminal stays the coordinator's
                // (its report names the `ghostex` verb that fixes it, state.rs `screen_fix`).
                _ if answerable_on_screen(shown) => "dialog",
                _ => return None,
            };
            let detected_at = notice
                .as_ref()
                .and_then(|notice| notice.get("detectedAt"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            (kind, key_of_thread(&format!("{notice_kind}:{detected_at}")))
        }
    };
    let mut card = json!({ "key": key, "kind": kind });
    /*
    CDXC:Coordinators 2026-11-26 WHY:
    The stored prompt goes as its chat frame carries it (`prompt`); a trust question has none, and
    neither has OMP's terminal-only card. By the owner's decision (CDXC:SessionChat 2026-11-25
    DECISION in session_chat_send/omp_approval_answer.rs) such a card (a bash command that shows no
    unique request, a tool-only dialog such as annotation_open, an eval cell) has no Allow and no
    Deny in a coordinator. The chat core at upstream 56b2016cd (the closest core that can be
    checked; which core a released client carries is not known) draws a hook card's Allow and Deny
    beside any notice without rows, so the card carries the notice alone, as an eval cell's card
    always did; its key still names the stored prompt.
    */
    // The screen waits relayed since 2026-12-05 (`account`, `signIn`, `dialog`, `screen`) are the
    // notice alone, as the thread's own card draws it.
    let screen_wait = matches!(kind, "account" | "signIn" | "dialog" | "screen");
    if kind != "trust" && !terminal_only_omp && !screen_wait {
        if let Some(mut prompt) = stored_text
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
        {
            // Never the stored copy's own: `relay_card_to_show` works it out.
            if let Some(prompt) = prompt.as_object_mut() {
                prompt.remove("why");
            }
            card["prompt"] = prompt;
        }
    }
    // A Connectors card is the stored prompt alone; the others draw the screen's rows when it
    // shows the prompt (a trust question has nothing else), or OMP's terminal-only card.
    if kind != "connector"
        && (matches!(notice_kind.as_str(), "permissionPrompt" | "trustPrompt")
            || terminal_only_omp
            || screen_wait)
    {
        if let Some(notice) = notice {
            card["notice"] = notice;
        }
    }
    if kind == "connector" {
        card["labels"] = json!(stored.as_ref().map(connector_card_labels));
    }
    // The thread's Switch account opens its own chat's account panel, which the coordinator's
    // chat cannot aim at another session: its card lists the other saved accounts instead, each
    // answered as `accountUse` (the account panel's own switch) on the thread.
    if matches!(kind, "account" | "signIn") {
        if let Some(provider) = crate::accounts::reset_used::session_provider(session)
            .filter(|provider| !crate::accounts::launch::session_uses_own_login(*provider, session))
        {
            let current = session
                .pointer("/runtimeSettings/accountId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let others: Vec<Value> = crate::accounts::store::switchable(provider)
                .into_iter()
                .filter(|(id, _)| id != current)
                .map(|(id, name)| json!({ "accountId": id, "name": name }))
                .collect();
            if !others.is_empty() {
                card["switchTo"] = Value::Array(others);
            }
            // Another agent would take the chat off an account that keeps it apart.
            if kind == "account" && !crate::accounts::store::keeps_apart(current) {
                let offer = next_model_offer(&card["notice"]["accountWait"])
                    .or_else(|| switch_agent_offer(provider));
                if let Some(offer) = offer {
                    card["switchAgent"] = offer;
                }
            }
        }
        // A sign-in whose card only opens the terminal ("Finish signing in") and offers no other
        // account has no button here.
        if kind == "signIn"
            && card.get("switchTo").is_none()
            && !card["notice"]
                .get("actions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|action| action["kind"] == "restartAgent")
            && !answerable_on_screen(&card["notice"])
        {
            return None;
        }
    }
    // An agent without saved accounts offers the next model of the thread's list alone.
    if kind == "account" && card.get("switchAgent").is_none() {
        if let Some(offer) = next_model_offer(&card["notice"]["quotaWait"]) {
            card["switchAgent"] = offer;
        }
    }
    // An Any ACP agent's own name, so the card names it as its chat does. Optional: a client
    // without it title-cases `agent`. Read from the session, which says whether it is an Any ACP
    // agent (`acp-<id>`, or a Settings agent with icon `acp`); a plain custom agent whose id
    // matches a saved command's gets no name of that command's.
    if let Some(name) = any_acp_family(session)
        .as_deref()
        .and_then(crate::acp::local_command::saved_name_for_agent)
    {
        card["agentName"] = json!(name);
    }
    Some(card)
}

/// The other agent a thread at its usage limit can move to (Codex to Claude, Claude to Codex):
/// offered while that agent has a saved account a session could use. Picked, gxserver stops the
/// thread's wait, gives the same thread to that agent and tells it to carry on
/// (joined_chat/switch.rs `carry_on_with`). A thread on another computer, or one whose new agent did
/// not start, is carried on by its coordinator in a new thread (`switch_agent_message`).
///
/// CDXC:Coordinators 2026-12-09 DECISION: User, about a Codex thread's limit card that offered only
/// Turn on, Wait and Stop: "why isnt one of the options switch to claude for example or anothrr
/// account". Until 2026-12-24 the coordinator always started a new thread for it, because gxserver
/// had no way to give a running session another agent (CDXC:SessionChat 2026-12-24 in
/// joined_chat/role.rs).
fn switch_agent_offer(provider: crate::accounts::model::Provider) -> Option<Value> {
    use crate::accounts::model::Provider;
    let (other, agent_id, label) = match provider {
        Provider::Codex => (Provider::Claude, "claude", "Claude"),
        Provider::Claude => (Provider::Codex, "codex", "Codex"),
        Provider::Grok => return None,
    };
    (!crate::accounts::store::switchable(other).is_empty())
        .then(|| json!({ "agentId": agent_id, "label": label, "inPlace": true }))
}

/// The next model of the thread's own list, from its limit card (accounts/next_model.rs).
fn next_model_offer(wait: &Value) -> Option<Value> {
    let next = &wait["nextModel"];
    Some(json!({
        "agentId": next["agentId"].as_str()?,
        "label": next["label"].as_str()?,
        "inPlace": true,
    }))
}

/// "Codex" for `codex`, as a message to a coordinator names an agent.
fn agent_label(agent_id: &str) -> String {
    let name = crate::sidebar_hud::default_agent_name(agent_id).unwrap_or(agent_id);
    name.strip_suffix(" CLI").unwrap_or(name).to_string()
}

/// A thread's title as its coordinator's cards name it.
pub fn thread_title_of(session: &Value) -> String {
    super::endpoint::session_title_of(session)
}

/// What the coordinator (or lead) is told once the same thread goes on with the agent picked on its
/// limit card.
pub fn switched_agent_message(thread_ref: &str, thread_title: &str, label: &str) -> String {
    format!(
        "The user picked \"Switch to {label}\" on the usage limit card of thread {thread_ref} (\"{thread_title}\"): its accounts were out of room. The same thread goes on with {label} now, and Ghostex told it to carry on. Its task, folder, branch and work item stay as they are, so there is nothing to do: its next report comes as usual."
    )
}

/// What a lead is told when the user picks Switch to <agent> on a linked worker's limit card.
pub fn switch_agent_lead_message(worker_ref: &str, worker_title: &str, agent_id: &str) -> String {
    let label = agent_label(agent_id);
    format!(
        "The user picked \"Switch to {label}\" on the usage limit card of worker {worker_ref} (\"{worker_title}\"): its accounts are out of room, and Ghostex stopped its wait. Carry its work on in a new {label} worker: read what it did (`ghostex read-session-chat {worker_ref}`), then `ghostex lead start {agent_id}` with its original brief, what is already done, and the folder and branch to keep working in. Close the old one with `ghostex agents close {worker_ref}` when ready."
    )
}

/// What the coordinator is told when the user picks Switch to <agent> on a thread's limit card.
pub fn switch_agent_message(thread_ref: &str, thread_title: &str, agent_id: &str) -> String {
    let label = agent_label(agent_id);
    format!(
        "The user picked \"Switch to {label}\" on the usage limit card of thread {thread_ref} (\"{thread_title}\"): its accounts are out of room, and Ghostex stopped its wait. Carry its work on now in a new {label} thread: read what it did (`ghostex read-session-chat {thread_ref}`), then `ghostex coordinator start-thread --agent {agent_id}` with its original brief, what is already done, and the folder and branch to keep working in. Move its work item to the new thread, then close the old one with `ghostex agents close {thread_ref}`."
    )
}

/// Whether a usage limit's notice says the thread waits it out by itself: Wait was picked, the
/// account wait waits for the reset, the provider's own quota wait retries, or the agent says it
/// continues by itself (the same reading as state.rs `notice_auto_recover`).
fn limit_waits_by_itself(notice: &Value) -> bool {
    notice["accountWait"]["mode"] == "reset"
        || notice["accountWait"]["acknowledgedAt"].is_string()
        || notice["quotaWait"]["mode"] == "quotaWaiting"
        || notice["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("continues by itself"))
}

/// Whether a screen's notice gives its card something to send: a row to pick, or keys or Trust
/// and Remember (the relayed card's buttons, gx-chat-core relayed_approvals.rs `choices_in`).
fn answerable_on_screen(notice: &Value) -> bool {
    let rows = notice["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|choice| {
            !choice["label"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty()
        });
    let actions = notice["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|action| {
            action["kind"] == "trustAndRemember"
                || action["kind"] == "sendKeys" && action["send"].is_string()
        });
    rows || actions
}

/// The saved Any ACP agent family (`acp-<id>`) a session runs, if it runs one.
fn any_acp_family(session: &Value) -> Option<String> {
    [
        crate::agents::identity::locked_session_agent_id(session),
        crate::agents::identity::session_launch_agent_provider_id(session),
    ]
    .into_iter()
    .flatten()
    .find(|id| crate::acp::local_command::is_local_family(id))
}

/// One answer the user sent from a coordinator's chat, until the card it answered ends. It is
/// pending (`applied` false) from admission until the thread's answer path reports how it went
/// ([`settle_answer`]): only an applied one makes its card end as answered here.
#[derive(Clone, Debug)]
struct AnsweredHere {
    label: String,
    coordinator_title: String,
    at_ms: i64,
    applied: bool,
}

#[derive(Clone, Debug)]
struct LiveCard {
    key: String,
    card: Value,
    asked_ms: i64,
}

#[derive(Default)]
struct ThreadRelay {
    live: Option<LiveCard>,
    /// Ended cards, newest last.
    settled: Vec<(i64, Value)>,
    /// Answers sent from the coordinator's chat, by card key.
    answered_here: HashMap<String, AnsweredHere>,
    /// The card the thread itself last said it shows (`None`: none), and when that changed: the truth
    /// for every list and every pass that began before.
    shown: Option<(i64, Option<Value>)>,
    /// Its agent's turn is over, as after a Deny.
    turn_is_over: bool,
    /// Its agent was seen at work since the last card ended, so an idle row is a turn that is over.
    seen_at_work: bool,
    /// When a pass last listed the thread.
    listed_ms: i64,
}

/// What of a card says whose it is ([`track_approvals`] puts it there).
const WHOSE: [&str; 7] = [
    "serverId",
    "computer",
    "projectId",
    "sessionId",
    "title",
    "globalRef",
    "agent",
];

/// A thread's row, made while it waited on a card, after that card: nothing waits on the user.
pub(super) fn goes_on(row: &mut Map<String, Value>, turn_is_over: bool) {
    let state = if turn_is_over { "finished" } else { "working" };
    row.insert("state".into(), json!(state));
    row.insert("waitNeedsUser".into(), json!(false));
    row.insert("needsApproval".into(), json!(false));
}

fn key_of(card: Option<&Value>) -> Option<&str> {
    card.and_then(|card| card["key"].as_str())
}

impl ThreadRelay {
    fn live_key(&self) -> Option<&str> {
        self.live.as_ref().map(|live| live.key.as_str())
    }

    /// Ends the open card when the thread shows the card `current` instead of it, or none.
    fn end_unless(&mut self, current: Option<&str>, now: i64) {
        if let Some(live) = (self.live).take_if(|live| Some(live.key.as_str()) != current) {
            let card = ended(self, &live, current.is_some(), now);
            self.settled.push((now, card));
            let excess = self.settled.len().saturating_sub(SETTLED_PER_THREAD);
            self.settled.drain(..excess);
        }
    }

    /// `card`, which says whose it is, as the thread's open one: asked now, unless it was open.
    fn open(&mut self, key: String, mut card: Value, now: i64) -> (i64, Value) {
        // One that only waited its turn behind another did not end.
        (self.settled)
            .retain(|(_, card)| card["key"] != key.as_str() || card["status"] != "movedOn");
        (self.turn_is_over, self.seen_at_work) = (false, false);
        let live = self.live.get_or_insert_with(|| LiveCard {
            key,
            card: Value::Null,
            asked_ms: now,
        });
        // A computer that isn't connected now has no name to look up: the card keeps its own.
        if card["computer"] == "" && live.card["computer"].is_string() {
            card["computer"] = live.card["computer"].clone();
        }
        card["status"] = json!("open");
        card["askedAt"] = json!(iso(live.asked_ms));
        // Autopilot's line on the thread's card, shown on the relayed one too; older chat
        // cores ignore the field.
        let (_, project, session) = thread_key(&card);
        if let Some(line) = crate::autopilot::relayed_card_line(&project, &session) {
            card["autopilot"] = line;
        } else if let Some(card) = card.as_object_mut() {
            card.remove("autopilot");
        }
        live.card = card.clone();
        (live.asked_ms, card)
    }

    /// The thread says that it shows the card `current` now, or none: the one it showed ends and
    /// `current` takes its place, so a second approval is never out of the lists or unguarded
    /// ([`thread_card_waits_on_user`]) while it waits for a pass. A card with none to replace waits
    /// for the pass that is on its way, which knows whose coordinator lists it ([`Self::current`]).
    /// `false` when no list has to follow.
    fn show(&mut self, current: Option<&Value>, now: i64) -> bool {
        let key = key_of(current);
        let waited = matches!(&self.shown, Some((_, Some(_))));
        if self.live_key() == key && (key.is_some() || !waited) {
            return false;
        }
        self.shown = Some((now, current.cloned()));
        let since_listed = |(at, card): &(i64, Value)| (*at > self.listed_ms).then(|| card.clone());
        let last = match &self.live {
            Some(live) => Some(live.card.clone()),
            None => self.settled.last().and_then(since_listed),
        };
        let ends = self.live.is_some();
        self.end_unless(key, now);
        if let (Some(mut card), Some(key), Some(last)) = (current.cloned(), key, last) {
            for field in WHOSE {
                if let Some(value) = last.get(field) {
                    card[field] = value.clone();
                }
            }
            self.open(key.to_string(), card, now);
        }
        ends || self.live.is_some()
    }

    /// Whether the thread shows a card, also one that no list has yet.
    fn waits(&self) -> bool {
        self.live.is_some() || matches!(&self.shown, Some((_, Some(_))))
    }

    /// The card of a row read at `read_from` or later: the row's own, unless the thread said since
    /// what it shows. What it said before is in the row. Its word counts for the same command too:
    /// asked again it has the same key, and the row can hold the prompt that was answered.
    fn current(&mut self, of_row: Option<Value>, read_from: i64) -> Option<Value> {
        self.shown.take_if(|(at, _)| *at < read_from);
        match &self.shown {
            Some((_, said)) => said.clone(),
            None => of_row,
        }
    }
}

/// A relayed thread: the computer it runs on (empty for this one, else its gxserver's id), its
/// project and its session. A thread on another computer is relayed since 2026-12-05 (Q504,
/// remote_relay.rs).
pub(super) type RelayKey = (String, String, String);

pub(super) fn local_key(thread: &SessionKey) -> RelayKey {
    (String::new(), thread.0.clone(), thread.1.clone())
}

fn relays() -> &'static Mutex<HashMap<RelayKey, ThreadRelay>> {
    static RELAYS: OnceLock<Mutex<HashMap<RelayKey, ThreadRelay>>> = OnceLock::new();
    RELAYS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// How the card `live` of thread `thread` ended. `replaced`: the thread now shows another card.
/// An answer from the coordinator still pending when the card ends stays recorded, and the card
/// ends as it would without it until [`settle_answer`] reports the answer applied.
fn ended(relay: &mut ThreadRelay, live: &LiveCard, replaced: bool, now: i64) -> Value {
    let mut card = live.card.clone();
    card["settledAt"] = json!(iso(now));
    if let Some(answered) = relay
        .answered_here
        .get(&live.key)
        .filter(|answered| answered.applied)
    {
        answered_here(&mut card, answered);
        relay.answered_here.remove(&live.key);
        return card;
    }
    let connector_outcome = (live.card["kind"] == "connector")
        .then(|| live.card["prompt"]["toolUseId"].as_str())
        .flatten()
        .and_then(connector_card_outcome);
    let labels: Vec<String> = live.card["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|label| label.as_str().map(str::to_string))
        .collect();
    let (status, answer) = match connector_outcome {
        Some(
            picked @ (ConnectorCardAnswer::Approve
            | ConnectorCardAnswer::Always
            | ConnectorCardAnswer::AlwaysApp
            | ConnectorCardAnswer::Deny),
        ) => (
            "answeredInThread",
            connector_card_label_of(&labels, picked).unwrap_or_default(),
        ),
        Some(ConnectorCardAnswer::Held) => ("answeredInThread", "Held by Autopilot"),
        Some(ConnectorCardAnswer::Unread) => ("movedOn", ""),
        Some(ConnectorCardAnswer::Expired) => ("expired", ""),
        Some(ConnectorCardAnswer::Cancelled | ConnectorCardAnswer::Restarting) => ("movedOn", ""),
        None if replaced => ("movedOn", ""),
        None => ("answeredInThread", ""),
    };
    card["status"] = json!(status);
    if !answer.is_empty() {
        card["answer"] = json!(answer);
    }
    card
}

/// Marks the ended card `card` as answered from the coordinator's chat with `answered`.
fn answered_here(card: &mut Value, answered: &AnsweredHere) {
    card["status"] = json!("answeredHere");
    card["answer"] = json!(answered.label);
    card["answeredFrom"] = json!(answered.coordinator_title);
    card["settledAt"] = json!(iso(answered.at_ms));
}

/// Follows every listed thread's card from one tick to the next and returns the coordinator's
/// cards: the open ones first (oldest asked first), then the ones that ended in the last two
/// hours (newest first). Takes each row's `relay` off it, so a frame carries each card once.
/// `read_from` is when reading the rows began: what a thread said since about its card counts, not
/// the row a slow pass read before ([`show_card`]).
pub fn track_approvals(rows: &mut [Value], read_from: i64) -> Value {
    let now = now_ms();
    let mut relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
    let mut open = Vec::new();
    let mut settled = Vec::new();
    for row in rows.iter_mut() {
        let Some(object) = row.as_object_mut() else {
            continue;
        };
        let current = object.remove("relay");
        // A thread on another computer carries the card its computer read (remote_relay.rs), or
        // none from a computer that answers no read, which keeps "answer it there".
        let server_id = object
            .get("serverId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let thread: RelayKey = (
            server_id,
            object
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            object
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        let mut identity = json!({
            "projectId": thread.1,
            "sessionId": thread.2,
            "title": object.get("title").cloned().unwrap_or(Value::Null),
            "globalRef": object.get("globalRef").cloned().unwrap_or(Value::Null),
            "agent": object.get("agent").cloned().unwrap_or(Value::Null),
        });
        if !thread.0.is_empty() {
            identity["serverId"] = json!(thread.0);
            identity["computer"] = object.get("computer").cloned().unwrap_or(Value::Null);
        }
        let relay = relays.entry(thread.clone()).or_default();
        let asked = current.is_some();
        let current = relay.current(current, read_from);
        if asked && current.is_none() && !relay.waits() {
            goes_on(object, relay.turn_is_over);
        }
        let current_key = key_of(current.as_ref()).map(str::to_string);
        relay.end_unless(current_key.as_deref(), now);
        relay.listed_ms = now;
        if let (Some(mut card), Some(key)) = (current, current_key) {
            if let (Some(card), Some(identity)) = (card.as_object_mut(), identity.as_object()) {
                card.extend(identity.clone());
            }
            open.push(relay.open(key, card, now));
        }
        relay.settled.retain(|(at, _)| now - at < SETTLED_KEEP_MS);
        settled.extend(relay.settled.iter().cloned());
        // Answers recorded for a card that never showed again go with it.
        relay
            .answered_here
            .retain(|_, answered| now - answered.at_ms < SETTLED_KEEP_MS);
    }
    open.sort_by_key(|(asked, _)| *asked);
    settled.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    Value::Array(
        open.into_iter()
            .chain(settled)
            .map(|(_, card)| card)
            .collect(),
    )
}

/// `thread` shows the card `current` now, or none, and this is known of its agent's turn. The lists
/// built before follow it from then on ([`since`]); `false` when it is nothing to them.
pub(super) fn show_card(thread: &RelayKey, current: Option<&Value>, turn: TurnAfterCard) -> bool {
    let mut relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
    relays.get_mut(thread).is_some_and(|relay| {
        let was_over = relay.turn_is_over;
        if current.is_some() {
            // Also one that no list has yet, which `open` does not see.
            (relay.turn_is_over, relay.seen_at_work) = (false, false);
        }
        match turn {
            TurnAfterCard::Works => (relay.turn_is_over, relay.seen_at_work) = (false, true),
            TurnAfterCard::Over => relay.turn_is_over = true,
            TurnAfterCard::Idle => relay.turn_is_over |= relay.seen_at_work,
            TurnAfterCard::Unknown => {}
        }
        let shown = relay.show(current, now_ms());
        // A No in the terminal is known only after its card has gone.
        shown || (relay.turn_is_over != was_over && !relay.waits())
    })
}

/// Whether the card of `thread` ended and no pass has read its row since: until then the lists have
/// its state from [`show_card`].
pub(super) fn is_ahead_of_pass(thread: &RelayKey) -> bool {
    let relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
    (relays.get(thread)).is_some_and(|relay| matches!(&relay.shown, Some((_, None))))
}

/// The thread a row or a card of a coordinator's lists is about.
pub(super) fn thread_key(row: &Value) -> RelayKey {
    let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
    (text("serverId"), text("projectId"), text("sessionId"))
}

/// Whether one of these threads said something new about its card at `read_from` or later.
pub(super) fn any_shown_since(rows: &[Value], read_from: i64) -> bool {
    let relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
    rows.iter().any(|row| {
        let shown = (relays.get(&thread_key(row))).and_then(|relay| relay.shown.as_ref());
        shown.is_some_and(|(at, _)| *at >= read_from)
    })
}

/// What became of a card that was open when a list was built.
pub(super) struct Since {
    pub ended: Value,
    /// The card its thread asks instead.
    pub next: Option<Value>,
    /// The thread waits on another card, which may not be listed yet.
    pub waits: bool,
    pub turn_is_over: bool,
}

/// What became of `card`, open in a list built earlier; `None` while it is still asked.
pub(super) fn since(card: &Value) -> Option<Since> {
    let relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
    let relay = relays.get(&thread_key(card))?;
    // The same command asked again has the same key.
    let is_it = |live: &LiveCard| {
        live.card["key"] == card["key"] && live.card["askedAt"] == card["askedAt"]
    };
    if relay.live.as_ref().is_some_and(is_it) {
        return None;
    }
    let settled = (relay.settled.iter().rev())
        .find(|(_, settled)| settled["key"] == card["key"])
        .map(|(_, settled)| settled.clone());
    Some(Since {
        ended: settled.unwrap_or_else(|| {
            // Longer ago than the ended cards that are kept.
            let mut card = card.clone();
            card["status"] = json!("movedOn");
            card["settledAt"] = json!(iso(now_ms()));
            card
        }),
        next: relay.live.as_ref().map(|live| live.card.clone()),
        waits: relay.waits(),
        turn_is_over: relay.turn_is_over,
    })
}

/// Whether `thread`'s open card is an approval that was not answered, as far as anyone knows.
pub(super) fn is_open_unanswered(thread: &SessionKey) -> bool {
    let relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
    let live = relays
        .get(&local_key(thread))
        .and_then(|relay| relay.live.as_ref());
    live.is_some_and(|live| {
        let (project, session) = thread;
        let prompt = parse_stored_session_chat_prompt(&live.card["prompt"].to_string());
        let seen_at = live.card["notice"]["detectedAt"].as_str();
        matches!(prompt, Some(SessionChatInteractivePrompt::Approval { .. }))
            && !prompt
                .is_some_and(|it| over_approvals::stored_card_is_answered(project, session, &it))
            && !seen_at.is_some_and(|it| over_approvals::prompt_is_answered(project, session, it))
    })
}

/// The thread's open card, when its key is `key`.
fn live_card(thread: &RelayKey, key: &str) -> Option<Value> {
    relays()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(thread)
        .and_then(|relay| relay.live.as_ref())
        .filter(|live| live.key == key)
        .map(|live| live.card.clone())
}

/// The open card `key` in the chat of `coordinator`, for its Dismiss (dismissed_cards.rs).
pub(super) fn open_card_in(
    db: &rusqlite::Connection,
    coordinator: &SessionKey,
    key: &str,
) -> Result<Option<Value>, DomainStateError> {
    let open: Vec<(RelayKey, Value)> = relays()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(|(thread, relay)| {
            let live = relay.live.as_ref().filter(|live| live.key == key)?;
            Some((thread.clone(), live.card.clone()))
        })
        .collect();
    for (thread, card) in open {
        if thread_of(db, &thread, coordinator)? {
            return Ok(Some(card));
        }
    }
    Ok(None)
}

/// The refusal of an answer to the approval card `key`, which ended with no newer card in its
/// place: how it was answered. `None` when the thread shows another card, or never showed this one.
fn card_ended(thread: &RelayKey, key: &str) -> Option<DomainStateError> {
    let ended = {
        let relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
        let relay = relays.get(thread).filter(|relay| relay.live.is_none())?;
        relay
            .settled
            .iter()
            .rev()
            .map(|(_, card)| card)
            .find(|card| card["key"] == key && card["prompt"]["kind"] == "approval")?["prompt"]
            .clone()
    };
    let mut shown = Map::new();
    for (from, to) in [
        ("tool", "promptTool"),
        ("summary", "promptSummary"),
        ("toolUseId", "toolUseId"),
    ] {
        if let Some(value) = ended.get(from).filter(|value| value.is_string()) {
            shown.insert(to.to_string(), value.clone());
        }
    }
    Some(crate::session_chat_send::over_approvals::approval_over(
        &thread.1, &thread.2, &shown,
    ))
}

/// What a relayed answer names: the coordinator chat it was sent from and the card it answers.
#[derive(Clone, Debug)]
pub struct RelayedAnswer {
    pub thread: SessionKey,
    /// The thread's computer when it runs on another one: the answer goes there
    /// (answer_http.rs), which writes the thread's audit line.
    pub server_id: Option<String>,
    pub coordinator: SessionKey,
    pub key: String,
    /// The card's key on the thread's own computer (remote_relay.rs `with_own_key`).
    peer_key: String,
    pub label: String,
    coordinator_title: String,
    question: String,
    /// The hook approval the clicked card showed (tool, summary, call id), read from the relay's
    /// own snapshot of that card, which `live_card` checked is still the thread's.
    clicked_approval: Option<(String, Option<String>, Option<String>)>,
    /// A key or an account turned on, which leaves the card open (`NON_FINAL_KINDS`).
    pub non_final: bool,
}

impl RelayedAnswer {
    fn relay_key(&self) -> RelayKey {
        (
            self.server_id.clone().unwrap_or_default(),
            self.thread.0.clone(),
            self.thread.1.clone(),
        )
    }

    /// The `peerRelay` param that tells the thread's computer which card and coordinator this
    /// answer is for (remote_relay.rs `PEER_RELAY_PARAM`).
    pub fn peer_relay(&self) -> Value {
        json!({
            "coordinator": { "projectId": self.coordinator.0, "sessionId": self.coordinator.1 },
            "coordinatorTitle": self.coordinator_title,
            "key": self.peer_key,
            "label": self.label,
        })
    }

    /// An approval answer that names no card (an older coordinator chat's Deny named none) is
    /// given the tool, summary and call of the card it was clicked on: the relay's snapshot of
    /// that card, never the thread's newest stored card, which can already be the next request.
    /// An answer that names its card keeps what it names.
    pub fn name_clicked_approval(&self, params: &mut Map<String, Value>) {
        if params.get("kind").and_then(Value::as_str) != Some("approval")
            || params.contains_key("promptTool")
        {
            return;
        }
        let Some((tool, summary, tool_use_id)) = &self.clicked_approval else {
            return;
        };
        params.insert("promptTool".into(), json!(tool));
        if let Some(summary) = summary {
            params.insert("promptSummary".into(), json!(summary));
        }
        if let Some(id) = tool_use_id {
            params.insert("toolUseId".into(), json!(id));
        }
    }
}

fn refused(message: &str) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.to_string(),
    }
}

/*
CDXC:Coordinators 2026-11-06 FIX:
User: clicking Allow on a thread's relayed Bash permission card in the Main Coordinator's chat showed "That session is not one of this coordinator's threads." for a thread `coordinator start-thread` had started (its record named that coordinator), and the prompt then timed out in the thread. Cause: the chat core put the thread's projectId/sessionId on the answer, but both chat hosts (desktop native_chat/state.rs `rpc`, the phone's chat/rust/host.ts `sendRpc`) stamp the chat's own session onto every call, so gxserver read the coordinator itself as the thread and found no thread record. Every relayed kind (Connectors card, permission prompt, folder trust) went the same way. The thread is now taken from the relayed answer itself: `relayedFrom.thread` (the chat core names it since this fix), or, from a client that does not, the thread of this coordinator whose open card has the answered key; the answer is then applied to that thread's session (answer_http.rs). Since 2026-12-05 the thread can be on another computer (remote_relay.rs): the chat core names only its project and session, so it is the relayed thread with those ids whose open card has the answered key (`relayedFrom.thread.serverId`, when a client sends it, names the computer).
*/
/// The thread a relayed answer is for. The call's own session is the coordinator's chat whenever
/// a chat host sent it (hosts stamp their session on every call), so the thread comes from
/// `relayedFrom.thread`, else from the call when it names another session, else from the card key.
fn relayed_thread(
    db: &rusqlite::Connection,
    called: &SessionKey,
    from: &Value,
    coordinator: &SessionKey,
    key: &str,
) -> Result<RelayKey, DomainStateError> {
    let named = |field: &str| {
        from["thread"][field]
            .as_str()
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let named = (named("serverId"), named("projectId"), named("sessionId"));
    // The threads the card is open on, then those it ended on, whose refusal says how.
    let carrying: Vec<RelayKey> = {
        let relays = relays().lock().unwrap_or_else(PoisonError::into_inner);
        let open = relays
            .iter()
            .filter(|(_, relay)| relay.live.as_ref().is_some_and(|live| live.key == key));
        let ended = relays
            .iter()
            .filter(|(_, relay)| relay.settled.iter().any(|(_, card)| card["key"] == key));
        open.chain(ended)
            .map(|(thread, _)| thread.clone())
            .collect()
    };
    if !named.1.is_empty() && !named.2.is_empty() {
        // A chat core names no computer (cores before 2026-12-05 never do): a thread on another
        // computer is the one of those ids whose card was clicked.
        if named.0.is_empty() {
            if let Some(remote) = carrying
                .iter()
                .find(|thread| !thread.0.is_empty() && thread.1 == named.1 && thread.2 == named.2)
            {
                return Ok(remote.clone());
            }
        }
        return Ok(named);
    }
    if called != coordinator {
        return Ok(local_key(called));
    }
    for thread in carrying {
        if thread_of(db, &thread, coordinator)? {
            return Ok(thread);
        }
    }
    Err(refused(
        "That card changed before your answer arrived. Look at it again.",
    ))
}

use crate::agents::subworker_links::is_subworker_under;

/// Whether `thread` (on this computer or another) is a thread of `coordinator` or a worker
/// linked under a local lead (`lead_links`).
fn thread_of(
    db: &rusqlite::Connection,
    thread: &RelayKey,
    coordinator: &SessionKey,
) -> Result<bool, DomainStateError> {
    Ok(if thread.0.is_empty() {
        super::records::read_thread(db, &thread.1, &thread.2)?
            .is_some_and(|record| record.coordinator_key() == *coordinator)
            || crate::agents::lead_links::read_lead_link(db, &thread.1, &thread.2)?
                .is_some_and(|link| link.lead_key() == *coordinator)
            || is_subworker_under(db, "", &thread.1, &thread.2, coordinator)
    } else {
        super::read_remote_thread(db, thread)?
            .is_some_and(|record| record.coordinator_key() == *coordinator)
            || crate::agents::lead_links::read_remote_lead_link(db, &thread.0, &thread.1, &thread.2)
                .is_some_and(|link| link.lead_key() == *coordinator)
            || is_subworker_under(db, &thread.0, &thread.1, &thread.2, coordinator)
    })
}

/// `answerSessionChatPrompt` with `relayedFrom`: the answer is for a coordinator's thread, picked
/// on its relayed card. `None` when the answer is no relayed one. Checks that the thread belongs
/// to that coordinator, that the card it was picked on is still the thread's, and that the answer
/// is one a card sends; then marks the card answered from the coordinator until [`settle_answer`]
/// says how the answer went. Blocking.
pub fn begin_relayed_answer(
    db: &rusqlite::Connection,
    repository: &crate::domain::DomainRepository<'_>,
    thread: &SessionKey,
    params: &Map<String, Value>,
) -> Option<Result<RelayedAnswer, DomainStateError>> {
    let from = params.get("relayedFrom")?;
    Some((|| {
        let text = |key: &str| {
            from.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let coordinator = (text("projectId"), text("sessionId"));
        let key = text("key");
        if coordinator.0.is_empty() || coordinator.1.is_empty() || key.is_empty() {
            return Err(DomainStateError::bad_request(
                "A relayed answer names its coordinator and card.",
            ));
        }
        let kind = params
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !RELAYED_KINDS.contains(&kind) {
            return Err(DomainStateError::bad_request(
                "This card can't send that answer.",
            ));
        }
        let non_final = NON_FINAL_KINDS.contains(&kind);
        let relay_key = relayed_thread(db, thread, from, &coordinator, &key)?;
        if !thread_of(db, &relay_key, &coordinator)? {
            return Err(refused(
                "That session is not one of this coordinator's threads.",
            ));
        }
        let card = live_card(&relay_key, &key)
            .or_else(|| snoozes_without_card(kind, &key).then_some(Value::Null));
        let Some(card) = card else {
            return Err(card_ended(&relay_key, &key).unwrap_or_else(|| {
                refused("That card changed before your answer arrived. Look at it again.")
            }));
        };
        let coordinator_title = repository
            .get_session(&coordinator.0, &coordinator.1)
            .ok()
            .flatten()
            .map(|session| super::endpoint::session_title_of(&session))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "its coordinator".to_string());
        let label = from
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or("Answered")
            .chars()
            .take(120)
            .collect::<String>();
        let clicked_approval = card
            .get("prompt")
            .map(Value::to_string)
            .as_deref()
            .and_then(parse_stored_session_chat_prompt)
            .and_then(|prompt| match prompt {
                SessionChatInteractivePrompt::Approval {
                    tool,
                    summary,
                    tool_use_id,
                    ..
                } => Some((tool, summary, tool_use_id)),
                _ => None,
            });
        let answer = RelayedAnswer {
            thread: (relay_key.1.clone(), relay_key.2.clone()),
            server_id: (!relay_key.0.is_empty()).then(|| relay_key.0.clone()),
            coordinator,
            peer_key: card["peerKey"].as_str().unwrap_or(&key).to_string(),
            key: key.clone(),
            label: label.clone(),
            coordinator_title: coordinator_title.clone(),
            question: card_question(&card),
            clicked_approval,
            non_final,
        };
        if non_final {
            return Ok(answer);
        }
        relays()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(relay_key)
            .or_default()
            .answered_here
            .insert(
                key,
                AnsweredHere {
                    label,
                    coordinator_title,
                    at_ms: now_ms(),
                    applied: false,
                },
            );
        Ok(answer)
    })())
}

/// `answerSessionChatPrompt` with `peerRelay`, from the computer of the coordinator whose chat
/// shows this thread's card (`peer_server`, from its token; remote_relay.rs): the answer the user
/// picked there. `None` when the answer is no such one. Checks that the coordinator it names on
/// that computer started this thread, that the card it was picked on is still the one this
/// computer would relay, and that the answer is one a card sends. The thread's audit line names
/// that coordinator once [`settle_answer`] says it was applied. Blocking.
pub fn begin_peer_relayed_answer(
    repository: &crate::domain::DomainRepository<'_>,
    peer_server: &str,
    params: &Map<String, Value>,
) -> Option<Result<RelayedAnswer, DomainStateError>> {
    let peer = params.get(super::PEER_RELAY_PARAM)?;
    Some((|| {
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let field = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let thread = (field("projectId"), field("sessionId"));
        let coordinator = (
            text(&peer["coordinator"], "projectId"),
            text(&peer["coordinator"], "sessionId"),
        );
        let key = text(peer, "key");
        let kind = params
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !RELAYED_KINDS.contains(&kind) {
            return Err(DomainStateError::bad_request(
                "This card can't send that answer.",
            ));
        }
        let session = repository
            .get_session(&thread.0, &thread.1)?
            .filter(|session| {
                super::started_by_peer_coordinator(session, peer_server, &coordinator)
            })
            .ok_or_else(|| refused("That session is not one of this coordinator's threads."))?;
        let card = match super::peer_thread_card(&session) {
            Some(card) if card["key"].as_str() == Some(key.as_str()) => card,
            _ if snoozes_without_card(kind, &key) => Value::Null,
            None if kind == "approval" => {
                return Err(crate::session_chat_send::over_approvals::approval_over(
                    &thread.0, &thread.1, params,
                ))
            }
            _ => {
                return Err(refused(
                    "That card changed before your answer arrived. Look at it again.",
                ))
            }
        };
        let label = Some(text(peer, "label"))
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| "Answered".to_string())
            .chars()
            .take(120)
            .collect::<String>();
        let coordinator_title = Some(text(peer, "coordinatorTitle"))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "its coordinator".to_string())
            .chars()
            .take(120)
            .collect::<String>();
        let clicked_approval = card
            .get("prompt")
            .map(Value::to_string)
            .as_deref()
            .and_then(parse_stored_session_chat_prompt)
            .and_then(|prompt| match prompt {
                SessionChatInteractivePrompt::Approval {
                    tool,
                    summary,
                    tool_use_id,
                    ..
                } => Some((tool, summary, tool_use_id)),
                _ => None,
            });
        Ok(RelayedAnswer {
            thread,
            server_id: None,
            coordinator,
            peer_key: key.clone(),
            key,
            label,
            coordinator_title,
            question: card_question(&card),
            clicked_approval,
            non_final: NON_FINAL_KINDS.contains(&kind),
        })
    })())
}

/// An answer the CLI sent from inside an agent session (`agentCaller`, ghostex_cli/rpc.rs) for a
/// thread whose card waits on the user in its coordinator's chat: refused, whatever it answers,
/// so the coordinator cannot answer the thread's card around the relay. Answers to anything else
/// (an agent driving a test session, a thread's own question) go on as before.
pub fn refuse_agent_answer(
    thread: &SessionKey,
    params: &Map<String, Value>,
) -> Option<DomainStateError> {
    params.get("agentCaller")?;
    let kind = params
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !RELAYED_KINDS.contains(&kind) {
        return None;
    }
    let live = relays()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&local_key(thread))
        .is_some_and(|relay| relay.live.is_some())
        || super::peer_card_waits_on_user(&thread.0, &thread.1);
    if !live {
        return None;
    }
    Some(refused(
        "Only the user can answer this thread's approval: it is waiting on its card in the coordinator's chat. Tell the user it is there; never answer it for them.",
    ))
}

/// Whether a question card is the user's to answer, never the coordinator's: a Connectors card, or
/// Claude asking whether another model may carry on (model_switch_question.rs).
pub(crate) fn is_users_card(prompt: &SessionChatInteractivePrompt) -> bool {
    crate::connectors::is_connector_card(prompt)
        || crate::model_switch_question::is_model_switch_question(prompt)
}

/// Whether `kind` is an answer a relayed card sends (an approval's pick, not a plain message).
pub fn is_relayed_answer_kind(kind: &str) -> bool {
    RELAYED_KINDS.contains(&kind)
}

/// Whether the thread has an approval card waiting on the user in its coordinator's chat. An
/// empty `project_id` matches the session in any project (terminal input routes may name only
/// the session).
pub fn thread_card_waits_on_user(project_id: &str, session_id: &str) -> bool {
    if session_id.is_empty() {
        return false;
    }
    relays()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|((server, project, session), relay)| {
            server.is_empty()
                && session == session_id
                && (project_id.is_empty() || project == project_id)
                && (relay.waits()
                    // What it asks after an answer is known with the next reading of its screen.
                    || crate::session_chat_send::over_approvals::answer_is_unread(
                        project, session,
                    ))
        })
        || super::peer_card_waits_on_user(project_id, session_id)
}

/// What the card asked, in a line, for the thread's audit line.
fn card_question(card: &Value) -> String {
    let notice = &card["notice"];
    let from_notice = notice["permissionRequest"]["subject"]
        .as_str()
        .or_else(|| notice["title"].as_str());
    let from_prompt = card["prompt"]["questions"][0]["question"]
        .as_str()
        .map(|question| question.split("\n\n").next().unwrap_or_default())
        .or_else(|| card["prompt"]["summary"].as_str())
        .or_else(|| card["prompt"]["tool"].as_str());
    from_notice
        .or(from_prompt)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(200)
        .collect()
}

/*
CDXC:Coordinators 2026-11-25 WHY:
A relayed answer is pending from admission until the thread's answer path returns: for OMP's
approval that is once its send-queue guard typed the keys or typed nothing. A coordinator refresh
can see the card end meanwhile (the guard found the next request on screen); publishing that card
as answered here at that point told the user their click answered it when the guard was about to
refuse it. So a card that ends while its answer is pending ends as it would without the answer,
and becomes answered here only when this answer is applied; a refused answer is forgotten.
*/
/// Ends a relayed answer: a refused one is forgotten, so the card stays open (or, if it ended
/// meanwhile, keeps the end it had without this answer); an applied one marks its card answered
/// here, also when the card already ended, writes the thread's audit line ("Approved from Main
/// Coordinator") and republishes its chat.
pub(crate) fn settle_answer(
    state: &crate::server::AppState,
    answer: &RelayedAnswer,
    applied: bool,
) {
    if answer.non_final {
        return;
    }
    let mut ended_before = false;
    if let Some(relay) = relays()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&answer.relay_key())
    {
        if !applied {
            relay.answered_here.remove(&answer.key);
        } else {
            if let Some(answered) = relay.answered_here.get_mut(&answer.key) {
                answered.applied = true;
                answered.at_ms = now_ms();
            }
            // The card ended while the answer was pending: it becomes answered here now. A card
            // still open ends answered here by itself (`ended`); an earlier card with the same key
            // (the same command asked again, or one a dropped read ended) is not this answer's.
            let still_open = relay
                .live
                .as_ref()
                .is_some_and(|live| live.key == answer.key);
            if let Some((_, card)) = relay
                .settled
                .iter_mut()
                .rev()
                .filter(|_| !still_open)
                .find(|(_, card)| card["key"] == answer.key.as_str())
            {
                if let Some(answered) = relay.answered_here.remove(&answer.key) {
                    answered_here(card, &answered);
                    ended_before = true;
                }
            }
        }
    }
    if ended_before {
        super::card_wake::publish_lists(state, &answer.relay_key());
    }
    if applied {
        record_applied(state, answer);
    }
}

fn record_applied(state: &crate::server::AppState, answer: &RelayedAnswer) {
    // The coordinator's chat keeps a card for it. Without it the answer still went through.
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let (project_id, session_id) = &answer.coordinator;
        let noted = crate::inbox_deliveries::note_approval(
            &db,
            (project_id, session_id),
            &super::WorkThread {
                server_id: answer.server_id.clone().unwrap_or_default(),
                project_id: answer.thread.0.clone(),
                session_id: answer.thread.1.clone(),
            },
            &answer.key,
            &answer.question,
            &answer.label,
            now_ms(),
        );
        if noted.is_ok() {
            crate::server::republish_session_chat(state, project_id, session_id);
        }
    }
    // A thread on another computer: that computer wrote its audit line when it applied the answer.
    if answer.server_id.is_some() {
        return;
    }
    record_audit(
        &state.paths,
        &answer.thread,
        json!({
            "at": iso(now_ms()),
            "label": answer.label,
            "from": answer.coordinator_title,
            "fromProjectId": answer.coordinator.0,
            "fromSessionId": answer.coordinator.1,
            "question": answer.question,
        }),
    );
    crate::server::republish_session_chat(state, &answer.thread.0, &answer.thread.1);
}

/// Writes the thread's "“<answer>” from <coordinator>" line for a question the user answered in
/// that coordinator's Inbox (worker_question_ping.rs), the same line a relayed card's answer
/// leaves, and republishes the thread's chat.
pub(crate) fn record_inbox_answer_line(
    state: &crate::server::AppState,
    thread: &SessionKey,
    coordinator: &SessionKey,
    coordinator_title: &str,
    label: &str,
    question: &str,
) {
    record_audit(
        &state.paths,
        thread,
        json!({
            "at": iso(now_ms()),
            "label": label.chars().take(200).collect::<String>(),
            "from": coordinator_title,
            "fromProjectId": coordinator.0,
            "fromSessionId": coordinator.1,
            "question": question.trim().chars().take(200).collect::<String>(),
        }),
    );
    crate::server::republish_session_chat(state, &thread.0, &thread.1);
}

fn audit() -> &'static Mutex<Option<HashMap<String, Vec<Value>>>> {
    static AUDIT: OnceLock<Mutex<Option<HashMap<String, Vec<Value>>>>> = OnceLock::new();
    AUDIT.get_or_init(|| Mutex::new(None))
}

fn audit_key(thread: &SessionKey) -> String {
    format!("{}:{}", thread.0, thread.1)
}

/// Reads the audit lines a previous gxserver wrote, once; frames show nothing until then.
pub fn load_audit(paths: &GxserverPaths) {
    let mut audit = audit().lock().unwrap_or_else(PoisonError::into_inner);
    if audit.is_some() {
        return;
    }
    let stored = std::fs::read_to_string(paths.app_state_dir.join(AUDIT_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<HashMap<String, Vec<Value>>>(&text).ok())
        .unwrap_or_default();
    *audit = Some(stored);
}

fn record_audit(paths: &GxserverPaths, thread: &SessionKey, line: Value) {
    load_audit(paths);
    let snapshot = {
        let mut audit = audit().lock().unwrap_or_else(PoisonError::into_inner);
        let lines = audit.get_or_insert_with(HashMap::new);
        let entry = lines.entry(audit_key(thread)).or_default();
        entry.push(line);
        let excess = entry.len().saturating_sub(AUDIT_PER_THREAD);
        entry.drain(..excess);
        // Threads whose last line is long gone are dropped from the file.
        let now = now_ms();
        lines.retain(|_, entries| {
            entries.last().is_some_and(|line| {
                line["at"]
                    .as_str()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .is_some_and(|at| now - at.timestamp_millis() < 7 * 24 * 60 * 60 * 1000)
            })
        });
        serde_json::to_string(lines).unwrap_or_default()
    };
    let _ = std::fs::create_dir_all(&paths.app_state_dir);
    let _ = std::fs::write(paths.app_state_dir.join(AUDIT_FILE), snapshot);
}

/// Adds `relayedAnswers` to a thread's chat frame: the answers its coordinator's chat sent in the
/// last 12 hours, oldest first, which the thread's chat shows where its card was.
pub fn insert_relayed_answers(frame: &mut Map<String, Value>, project_id: &str, session_id: &str) {
    let audit = audit().lock().unwrap_or_else(PoisonError::into_inner);
    let Some(lines) = audit.as_ref().and_then(|audit| {
        audit.get(&audit_key(&(
            project_id.to_string(),
            session_id.to_string(),
        )))
    }) else {
        return;
    };
    let now = now_ms();
    let recent: Vec<Value> = lines
        .iter()
        .filter(|line| {
            line["at"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| now - at.timestamp_millis() < AUDIT_SHOW_MS)
        })
        .cloned()
        .collect();
    // Sent even when every line is old, so an open chat drops the last one.
    frame.insert("relayedAnswers".to_string(), Value::Array(recent));
}

/// The waiting report's last paragraph when the thread's card is relayed to the coordinator's
/// chat: the user answers it there, and the coordinator never does.
pub const RELAYED_REPORT_NOTE: &str = "This card is also in the user's chat with you: under this report, in the Needs you pill above the chat box and on the board. Tell the user it is waiting there for them. Never answer it yourself, and don't ask them about it again once the card says it was answered.";

#[cfg(test)]
mod tests {
    use super::*;

    fn session_with_prompt(prompt: &Value) -> Value {
        json!({
            "projectId": "P1",
            "sessionId": "G2",
            "runtimeSettings": {
                "agentActivity": { "sessionChatPrompt": prompt.to_string() }
            }
        })
    }

    #[test]
    fn a_shown_approval_says_which_level_asked_and_never_trusts_the_stored_reason() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let mut session = session_with_prompt(&json!({
            "kind": "approval", "tool": "Bash", "summary": "git push", "toolUseId": "t1",
            "why": { "level": "auto", "from": "chat", "canStop": true, "counts": "now", "deletesChecked": true },
        }));
        session["agentId"] = json!("claude");
        let runtime = session["runtimeSettings"].as_object_mut().unwrap();
        runtime.insert("nonCliMode".into(), json!(true));
        runtime.insert("acpFamily".into(), json!("claude"));
        runtime.insert("acpApprovalLevel".into(), json!("full-access"));
        let plain = relay_card(&session).expect("an approval relays");
        assert!(plain["prompt"]["why"].is_null());
        // On Skip permissions there is nothing left to switch, whatever the stored card claims.
        let shown = with_why(&paths, &session, plain.clone());
        assert_eq!(shown["prompt"]["why"]["from"], "earlier");
        assert_eq!(shown["prompt"]["why"]["canStop"], false);
        session["runtimeSettings"]["acpApprovalLevel"] = json!("ask");
        let shown = with_why(&paths, &session, plain);
        assert_eq!(shown["prompt"]["why"]["level"], "ask");
        assert_eq!(shown["prompt"]["why"]["canStop"], true);
    }

    fn row(session: &str, relay: Option<Value>) -> Value {
        let mut row = json!({
            "projectId": "P1",
            "sessionId": session,
            "title": "Outdated deps audit",
            "globalRef": format!("S1:P1:{session}"),
        });
        if let Some(relay) = relay {
            row["relay"] = relay;
        }
        row
    }

    #[test]
    fn a_connector_card_and_a_hook_approval_are_relayed_and_a_question_is_not() {
        let connector = json!({
            "kind": "question",
            "questions": [{"question": "Allow this agent to run X through Composio?", "multiSelect": false, "options": [{"label": "Approve"}, {"label": "Always allow"}, {"label": "Deny"}]}],
            "toolUseId": "connectorcard:abc",
        });
        let card = relay_card(&session_with_prompt(&connector)).expect("a connector card relays");
        assert_eq!(card["kind"], "connector");
        assert_eq!(card["prompt"]["toolUseId"], "connectorcard:abc");
        assert_eq!(card["labels"][1], "Always allow");

        let approval = json!({"kind": "approval", "tool": "Bash", "summary": "rm -rf tmp"});
        let card = relay_card(&session_with_prompt(&approval)).expect("an approval relays");
        assert_eq!(card["kind"], "permission");
        assert_eq!(card["prompt"]["summary"], "rm -rf tmp");

        let question = json!({
            "kind": "question",
            "questions": [{"question": "Which layout?", "multiSelect": false, "options": [{"label": "A"}]}],
            "toolUseId": "toolu_1",
        });
        assert!(relay_card(&session_with_prompt(&question)).is_none());
    }

    #[test]
    fn a_card_answered_here_ends_as_answered_here_and_one_that_vanished_as_answered_in_thread() {
        let relay = json!({"key": "k1", "kind": "permission", "prompt": {"kind": "approval", "tool": "Bash"}});
        let mut rows = vec![
            row("G-track-1", Some(relay.clone())),
            row(
                "G-track-2",
                Some(json!({"key": "k2", "kind": "permission"})),
            ),
        ];
        let cards = track_approvals(&mut rows, now_ms());
        assert!(
            rows[0].get("relay").is_none(),
            "the row hands its card over"
        );
        let open: Vec<_> = cards
            .as_array()
            .unwrap()
            .iter()
            .filter(|card| card["status"] == "open")
            .collect();
        assert_eq!(open.len(), 2);
        assert_eq!(open[0]["title"], "Outdated deps audit");

        relays()
            .lock()
            .unwrap()
            .get_mut(&local_key(&("P1".to_string(), "G-track-1".to_string())))
            .unwrap()
            .answered_here
            .insert(
                "k1".to_string(),
                AnsweredHere {
                    label: "Yes".to_string(),
                    coordinator_title: "Main Coordinator".to_string(),
                    at_ms: now_ms(),
                    applied: true,
                },
            );
        let mut rows = vec![row("G-track-1", None), row("G-track-2", None)];
        let cards = track_approvals(&mut rows, now_ms());
        let by_thread = |session: &str| {
            cards
                .as_array()
                .unwrap()
                .iter()
                .find(|card| card["sessionId"] == session)
                .cloned()
                .unwrap()
        };
        let here = by_thread("G-track-1");
        assert_eq!(here["status"], "answeredHere");
        assert_eq!(here["answer"], "Yes");
        assert_eq!(here["answeredFrom"], "Main Coordinator");
        assert_eq!(by_thread("G-track-2")["status"], "answeredInThread");
    }

    #[test]
    fn an_agents_answer_to_a_relayed_card_is_refused_and_a_persons_is_not() {
        let mut rows = vec![row(
            "G-track-4",
            Some(json!({"key": "k4", "kind": "permission"})),
        )];
        track_approvals(&mut rows, now_ms());
        let thread = ("P1".to_string(), "G-track-4".to_string());
        let agent =
            json!({"kind": "approval", "approvalSend": "1", "agentCaller": "G-coordinator"});
        assert!(refuse_agent_answer(&thread, agent.as_object().unwrap()).is_some());
        let person = json!({"kind": "approval", "approvalSend": "1"});
        assert!(refuse_agent_answer(&thread, person.as_object().unwrap()).is_none());
        let elsewhere = ("P1".to_string(), "G-test-drive".to_string());
        assert!(refuse_agent_answer(&elsewhere, agent.as_object().unwrap()).is_none());
    }

    /// The 2026-11-06 bug: a thread `coordinator start-thread` started, its Bash permission prompt
    /// relayed, and Allow in the coordinator's chat refused as "not one of this coordinator's
    /// threads", because the chat host stamped the coordinator's own session on the answer.
    #[test]
    fn a_relayed_answer_reaches_a_start_thread_thread_whatever_session_the_host_stamped() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).expect("storage init");
        let db = crate::storage::open_gxserver_database(&paths).expect("open db");
        let repository = crate::domain::DomainRepository::new(&db, "S1");
        // What `coordinator start-thread` records.
        super::super::records::link_thread(&db, "P1", "G-st-thread", "P1", "G-st-coord", "Build")
            .expect("link thread");
        let mut rows = vec![row(
            "G-st-thread",
            Some(
                json!({"key": "k-st", "kind": "permission", "prompt": {"kind": "approval", "tool": "Bash", "summary": "mkdir exp"}}),
            ),
        )];
        track_approvals(&mut rows, now_ms());
        let coordinator = ("P1".to_string(), "G-st-coord".to_string());
        let thread = ("P1".to_string(), "G-st-thread".to_string());
        let answer = |relayed_from: Value| {
            let params = json!({
                "projectId": "P1", "sessionId": "G-st-coord",
                "kind": "approval", "approvalSend": "1",
                "relayedFrom": relayed_from,
            });
            begin_relayed_answer(&db, &repository, &coordinator, params.as_object().unwrap())
                .expect("a relayed answer")
        };
        // A client from before the fix names only the coordinator and the card.
        let old = answer(json!({"projectId": "P1", "sessionId": "G-st-coord", "key": "k-st"}))
            .expect("the thread is found by its card");
        assert_eq!(old.thread, thread);
        relays()
            .lock()
            .unwrap()
            .get_mut(&local_key(&thread))
            .unwrap()
            .answered_here
            .clear();
        // The chat core now names the thread too.
        let named = answer(json!({
            "projectId": "P1", "sessionId": "G-st-coord", "key": "k-st",
            "thread": {"projectId": "P1", "sessionId": "G-st-thread"},
        }))
        .expect("the named thread is answered");
        assert_eq!(named.thread, thread);
        // Another coordinator still cannot answer it.
        let other = json!({
            "projectId": "P1", "sessionId": "G-st-thread",
            "kind": "approval",
            "relayedFrom": {"projectId": "P1", "sessionId": "G-st-other", "key": "k-st"},
        });
        let refused = begin_relayed_answer(&db, &repository, &thread, other.as_object().unwrap())
            .expect("a relayed answer");
        assert!(refused
            .unwrap_err()
            .message
            .contains("not one of this coordinator's threads"));
    }

    #[test]
    fn two_threads_asking_for_the_same_command_have_two_keys() {
        let prompt = json!({"kind": "approval", "tool": "Bash", "summary": "npm run build"});
        let key = |session: &str| {
            let card = relay_card(&json!({
                "projectId": "P1", "sessionId": session, "agentId": "claude",
                "runtimeSettings": {"agentActivity": {"sessionChatPrompt": prompt.to_string()}},
            }));
            card.expect("an approval card")["key"].clone()
        };
        assert_ne!(key("G-one"), key("G-two"));
        assert_eq!(key("G-one"), key("G-one"));
    }

    #[test]
    fn a_card_replaced_by_another_moved_on() {
        let mut rows = vec![row("G-track-3", Some(json!({"key": "a", "kind": "trust"})))];
        track_approvals(&mut rows, now_ms());
        let mut rows = vec![row("G-track-3", Some(json!({"key": "b", "kind": "trust"})))];
        let cards = track_approvals(&mut rows, now_ms());
        let cards = cards.as_array().unwrap();
        assert_eq!(cards[0]["status"], "open");
        assert_eq!(cards[0]["key"], "b");
        assert!(cards
            .iter()
            .any(|card| card["key"] == "a" && card["status"] == "movedOn"));
    }
}
