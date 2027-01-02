//! The computer a chat's session runs on, when that is another computer: the calm card above the
//! chat box while it is offline, and the messages this computer holds for it until it is back.
//!
//! CDXC:RemoteMachines 2026-11-08 DECISION:
//! User, on the red "Couldn't reach Ghostex. It may be restarting." line a chat showed while its computer (a Windows PC) was simply switched off: "this notice ... sucks". Picked on the offline-notice page: the card above the chat box names the computer, "Windows PC is offline · last seen 2h ago" (Q1830 "offline", Q1831 "card", with the "Worked for …" bar below the card: "pls swap the placement of the working bar and this new card"); Retry is its only action (Q1835); a message sent meanwhile is held and goes out by itself when the computer is back (Q1832 "hold"), held on this computer's gxserver (Q1833) for at most 24 hours, then back to the box with a note (Q1834); a send that gets no answer for 10 s checks the computer at once instead of spinning until the link drops (Q1838 "check fast"); the phone does the same in this release (Q1839). The old "Couldn't reach Ghostex" words stay only for this computer's own Ghostex restarting. Since 2026-11-20 the card is a row of the dock above the chat box, the one bar there (CDXC:SessionChat 2026-11-20 in extras/dock_stack.rs); its words, last seen and Retry are the same.
//!
//! CDXC:RemoteMachines 2026-12-17 DECISION:
//! User, on the "m7-arch is offline" card a Windows PC showed while only its own Tailscale was off: "it's wrong. actually just tailscale wasnt running on my windows machine so it couldn't access arch machine. pls fix this". This computer only knows it can't reach the other one, not why (switched off, asleep, or no route because Tailscale or a VPN is down on either side), so the card says "Can't reach m7-arch" and tells what to check, instead of "is offline", which blamed the other computer. Supersedes the "is offline" title of Q1830; the card, last seen, Retry and the hold are unchanged.
//!
//! CDXC:RemoteMachines 2026-12-31 DECISION:
//! User, asked "Should the phone itself keep a message you send while its computer is offline?": "Keep it on the phone" (Q5 of the 15.2 connection work). When none of the user's other computers can hold it, the phone does: the row says "Sends when Windows PC is back" at once with Cancel, it survives closing the app, it is sent exactly once when the phone reaches the computer again, and after 24 hours it goes back into the chat box. The phone can only send while Ghostex is open on it, so a computer that can hold the message stays the first choice. Supersedes the "Not sent" row there (Q1839).
//! SEE-ALSO: server/src/connected_computers/held_sends.rs (the hold itself), apps/desktop/src/app/gx_chat/computer.rs (the desktop host's half), apps/mobile/app/src/chat/rust/computer.ts (the phone's).

use ghostex_gx_protocol::StartupDelivery;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::composer::submission::SubmissionMode;
use crate::composer::unsend::unanswered;
use crate::effect::Effect;
use crate::event::Event;
use crate::state::{ChatContext, ChatState, FailedSend, PendingSend, UnsentSend};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The id every held message carries, so the queue's Remove reaches [`cancel`] instead.
pub const HELD_PREFIX: &str = "held-";
/// The id of a message this device keeps itself, before its row's own.
const KEPT_PREFIX: &str = "held-kept-";
const TIMER_KEPT: &str = "a:computer-kept";
/// When a kept message is tried again although nothing said that the computer is back: the host may
/// count one as there that no call reaches.
const KEPT_TRY_MS: f64 = 30_000.0;
/// How long gxserver knows an id. After that its "I don't have it" says nothing.
const KNOWN_FOR_MS: i64 = 24 * 60 * 60 * 1000;
/// How long this device keeps a message: a day, as another computer does, less the time its last
/// try may take. gxserver forgets an id a day after its last use
/// (server/src/session_chat_send_requests.rs), and one it forgot would be typed twice.
const KEPT_FOR_MS: i64 = (24 * 60 - 5) * 60 * 1000;
/// How long after it was sent another computer may still be asked to hold a message: it counts a
/// whole day of its own from then, and the chat's computer forgets an id after one.
const HANDED_ON_FOR_MS: i64 = 5 * 60 * 1000;
/// How long the kept messages let the ones go first that another computer holds, from the last of
/// those that went: it looks every 15 s (server/src/connected_computers/held_sends.rs).
const BEHIND_HELD_MS: f64 = 30_000.0;
const TIMER_HELD_POLL: &str = "a:computer-held-poll";
/// While messages wait for what another computer holds, its list is asked for again when it got no
/// answer this long: the call may be on a connection that is gone, and the phone gives it 75 s.
const LIST_AGAIN_MS: f64 = 10_000.0;
const TIMER_LIST_AGAIN: &str = "a:computer-list-again";
const TIMER_CHECK: &str = "a:computer-check";
const TIMER_RETRY: &str = "a:computer-retry";
const TIMER_SEND_WAIT: &str = "a:computer-send-wait";
/// How long Retry shows that it is trying: a failed connect is known after about 8 s.
const RETRY_SHOWN_MS: f64 = 10_000.0;
/// How often the held messages are read again while any wait, so one that went out disappears.
const HELD_POLL_MS: f64 = 5_000.0;
/// A message that got no answer this long has the computer checked (Q1838 "check fast"): the link
/// to a computer that was switched off still looks up for 45 to 60 s.
const CHECK_AFTER_MS: f64 = 10_000.0;
/// A wait that is over by this much ended while the app was asleep: its timer fires on time.
const SLEPT_MS: f64 = 5_000.0;

/// How many ids of cancelled holds are remembered: answers are late by seconds, not by messages.
const TAKEN_OFF_KEPT: usize = 20;

/// What the host knows about the computer the session runs on ([`Event::ComputerChanged`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionComputer {
    /// The computer's name as the app shows it ("Windows PC").
    pub name: String,
    /// The session runs on another computer, not this one's own gxserver.
    pub remote: bool,
    /// A computer link can read chats and projects but not the full session details.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub session_only: bool,
    /// The app can't reach it now.
    pub offline: bool,
    /// The link to it failed for a reason that is not the network (a refused sign-in, a pairing
    /// to redo, an install waiting for approval), which the app names where the computer is
    /// listed: the card then leaves out its network hint. Hosts that do not tell leave it off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub setup_problem: bool,
    /// When this app was last connected to it, epoch milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen_ms: Option<f64>,
    /// Its gxserver's server id, when the app knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// The app's own id for it, which this computer's gxserver also knows it by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// When the computer last gave the host a sign: it answered a check ([`Effect::HostAction`]
    /// `checkComputer`), so the agent is slow and the computer not off, or its connection was made
    /// or checked anew.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_at_ms: Option<f64>,
    /// How long a message keeps going to the computer itself, under its one id, before it is held,
    /// milliseconds. The phone tells it: its connection is gone for a moment on every change of
    /// network, and often no other computer of its own could hold the message, which was then given
    /// up although the new connection was already there. Hosts that hold on their own gxserver
    /// leave it off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send_wait_ms: Option<f64>,
    /// The device keeps a message itself when nothing else can hold it, and sends it once the
    /// computer is there and `send_wait_ms` says that it takes an id once. The phone; off for a
    /// computer known to be too old for that.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keeps_sends: bool,
    /// Names the pairing with this computer. The host gives the entry another one before the entry
    /// can lead to another computer, and keeps it on the device ([`is_its_computer`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pairing: Option<String>,
}

/// One message this computer holds for the session's computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeldMessage {
    pub id: String,
    pub text: String,
    pub image_paths: Vec<String>,
    pub held_at_ms: i64,
    /// Its delivery is running now.
    pub sending: bool,
    pub send_request_id: Option<String>,
    /// A call with it had left for the chat's computer before it was held, which may have it.
    pub tried: bool,
}

/// A `holdSessionChatSend` call in flight.
#[derive(Clone, Debug, PartialEq)]
struct Hold {
    /// The call that asks for it. `None` while it waits for the ones before it ([`ask_to_hold`]).
    request: Option<u64>,
    /// The local id of the row it draws.
    local_id: String,
    /// The message, for the row it becomes when nothing can hold it.
    unsent: UnsentSend,
    /// It went to the computer itself already, past what is held.
    past_held: bool,
    /// The computer itself said meanwhile that it has it ([`arrived`]), or another call takes it off
    /// hold already ([`withdrawn`]): this one's answer has nothing to tell the reader.
    arrived: bool,
}

/// How many times the list of held messages has to come without a message before it counts as not
/// held: the first ones may have been read before its hold arrived.
const LISTS_UNTIL_SURE: u8 = 4;
/// The last of them comes this much later: a hold that left over a connection that was given up
/// can still be on its way for that long.
const LAST_LIST_MS: f64 = 120_000.0;

/// A message that is being taken off hold.
#[derive(Clone, Debug, PartialEq)]
struct Cancel {
    request: u64,
    held_id: String,
    send_request_id: Option<String>,
    /// It came back unsent, and these words of it go back to the chat box.
    returned: Option<String>,
    /// The reader took it back, and has its words.
    pressed: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct UnsureHold {
    /// The message's `sendRequestId`.
    id: String,
    lists: u8,
    /// Lists before that don't count.
    look_at_ms: f64,
    /// The reader took the message back (Edit, Remove, Cancel): it comes off hold when it shows.
    revoked: bool,
}

/// The computer's part of the chat state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComputerState {
    pub computer: Option<SessionComputer>,
    pub held: Vec<HeldMessage>,
    /// A message got no answer for [`CHECK_AFTER_MS`]: since when the computer is being checked.
    pub checking_since_ms: Option<f64>,
    /// Retry was pressed and nothing has come of it yet.
    pub retrying: bool,
    /// Since when the computer is known to be offline; `None` while it is not, and when it was
    /// before this chat opened and nobody knows since when.
    offline_since_ms: Option<f64>,
    holds: Vec<Hold>,
    /// The questions for the list that are still out, oldest first.
    lists: Vec<u64>,
    /// The answers to this question and the ones before it say nothing new any more.
    lists_over: u64,
    /// What another computer holds was read since this chat opened.
    list_read: bool,
    /// `cancelHeldSessionChatSend` calls in flight, and whether the text goes back to the box.
    cancels: Vec<Cancel>,
    /// Messages whose hold got no answer, so another computer may hold them all the same.
    unsure_holds: Vec<UnsureHold>,
    /// Returned messages already put back in the box, so a second read does not do it twice.
    returned_seen: Vec<String>,
    /// The held ids a cancel took off, the last [`TAKEN_OFF_KEPT`]. The other computer never uses
    /// one again, so an answer that still names one is older than the cancel.
    taken_off: Vec<String>,
    /// The computer gave a sign while the head message's call was out ([`is_there`]).
    there_while_out: bool,
    /// The kept messages wait until then for a sign of the computer ([`settle_kept`]).
    try_kept_at_ms: f64,
    /// Since when the computer is there and no message held by another one went ([`watch_held`]).
    held_still_since_ms: Option<f64>,
    local_counter: u64,
}

/// The session's computer, when it is another one.
pub(crate) fn remote(state: &ChatState) -> Option<&SessionComputer> {
    state
        .session
        .computer
        .computer
        .as_ref()
        .filter(|computer| computer.remote)
}

pub(crate) fn name(state: &ChatState) -> String {
    remote(state)
        .map(|computer| computer.name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "The computer".to_string())
}

/// Whether a send should be held instead of tried: the session's computer is known to be offline.
pub fn holds_sends(state: &ChatState) -> bool {
    remote(state).is_some_and(|computer| computer.offline)
}

/// Whether the session's computer can be asked something.
pub(crate) fn reachable(state: &ChatState) -> bool {
    remote(state).is_some_and(|computer| !computer.offline)
}

/// Whether messages sent earlier are still held for the computer.
pub(crate) fn holds_earlier(state: &ChatState) -> bool {
    remote(state).is_some() && !state.session.computer.held.is_empty()
}

/// Whether a refused send should be held: the session is on another computer and the call never
/// reached it.
pub fn holds_refusal(state: &ChatState, code: Option<&str>) -> bool {
    remote(state).is_some() && matches!(code, None | Some("unreachable" | "computerUnreachable"))
}

/// Whether the head message still goes to the computer itself instead of being held: the host gives
/// it time ([`SessionComputer::send_wait_ms`]) and that is not over. It counts from the message's
/// first call, and from the moment the computer went offline when that was later or when no call
/// has left yet: a computer away for longer gets none.
pub(crate) fn may_try(state: &ChatState, context: &ChatContext) -> bool {
    let Some(wait) = remote(state).and_then(|computer| computer.send_wait_ms) else {
        return false;
    };
    let owed_since = state
        .composer
        .submitting
        .as_ref()
        .and_then(|submission| submission.unanswered_since)
        .map(|since| since as f64);
    let away_since = state.session.computer.offline_since_ms;
    match (owed_since, away_since) {
        (Some(owed), away) => {
            let waited = context.now_ms - away.map_or(owed, |away| owed.max(away));
            waited < wait || waited > wait + SLEPT_MS
        }
        (None, Some(since)) => context.now_ms - since < wait,
        (None, None) => !holds_sends(state),
    }
}

/// The phone's clock goes on while the app is in the background, where nothing connects. The time
/// of a waiting message counts from the moment the chat is on screen again.
fn count_anew(state: &mut ChatState, context: &ChatContext, shown: bool) {
    let Some(wait) = remote(state).and_then(|computer| computer.send_wait_ms) else {
        return;
    };
    let away = state.session.computer.offline_since_ms.unwrap_or(0.0);
    let Some(submission) = state.composer.submitting.as_mut() else {
        return;
    };
    let Some(owed) = submission.unanswered_since else {
        return;
    };
    let waited = context.now_ms - away.max(owed as f64);
    if shown || waited > wait + SLEPT_MS {
        submission.unanswered_since = Some(context.now_millis());
        state.core.timers.arm(TIMER_SEND_WAIT, context.now_ms, wait);
    }
}

/// Retry: the computer gets its whole time once more. `None` on a host that holds at once.
pub(crate) fn count_from_now(state: &mut ChatState, context: &ChatContext) -> Option<i64> {
    let wait = remote(state).and_then(|computer| computer.send_wait_ms)?;
    state.core.timers.arm(TIMER_SEND_WAIT, context.now_ms, wait);
    Some(context.now_millis())
}

/// Retry on a message whose computer is away: the host connects to it.
pub(crate) fn reconnect(state: &ChatState) -> Option<Effect> {
    holds_sends(state).then(|| Effect::HostAction {
        action: "reconnectComputer".to_string(),
        params: Box::new(json!({})),
    })
}

/// The message taken back may still wait on the host for a connection: it must not go out on it.
/// Only a host that waits is told ([`SessionComputer::send_wait_ms`]).
pub(crate) fn give_up_send(state: &ChatState) -> Option<Effect> {
    remote(state).filter(|computer| computer.send_wait_ms.is_some())?;
    let submission = state.composer.submitting.as_ref()?;
    submission.request?;
    Some(Effect::HostAction {
        action: "giveUpSend".to_string(),
        params: Box::new(json!({
            "sendRequestId": submission.send_request_id,
            "draftVersion": submission.version,
        })),
    })
}

/// The head message's call left: from now the computer owes it an answer.
pub(crate) fn call_left(state: &mut ChatState, context: &ChatContext) {
    let Some(wait) = remote(state).and_then(|computer| computer.send_wait_ms) else {
        return;
    };
    let Some(submission) = state.composer.submitting.as_mut() else {
        return;
    };
    if submission.unanswered_since.is_none() {
        submission.unanswered_since = Some(context.now_millis());
        state.core.timers.arm(TIMER_SEND_WAIT, context.now_ms, wait);
    }
}

/// What a message says while it waits for the connection to its computer.
pub(crate) fn waiting_words(state: &ChatState, code: Option<&str>) -> Option<String> {
    remote(state)
        .filter(|computer| {
            computer.send_wait_ms.is_some() && matches!(code, None | Some("unreachable"))
        })
        .map(|_| {
            format!(
                "Connecting to {}. This sends when it’s connected.",
                name(state)
            )
        })
}

/// What a call nobody answered says for a session on another computer, in place of the words for
/// this computer's own Ghostex restarting.
pub fn unreachable_message(state: &ChatState) -> Option<String> {
    remote(state).map(|_| format!("Couldn't reach {}.", name(state)))
}

/// "2h ago", for the card's last-seen time.
fn ago(now_ms: f64, then_ms: f64) -> String {
    let minutes = ((now_ms - then_ms).max(0.0) / 60_000.0).floor() as i64;
    match minutes {
        0 => "just now".to_string(),
        1..=59 => format!("{minutes}m ago"),
        60..=1439 => format!("{}h ago", minutes / 60),
        _ => format!("{}d ago", minutes / 1440),
    }
}

/// The card above the chat box.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerNotice {
    /// "Can't reach Windows PC", or "Windows PC isn't answering" while it is being checked.
    pub title: String,
    /// "last seen 2h ago", or "checking…".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// It is being checked: the renderer draws a spinner instead of Retry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checking: bool,
    /// What to check while it can't be reached, shown when the row is opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The last-seen time alone, "2h", as an Inbox row's age.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<String>,
}

/// What to check while another computer can't be reached: this computer can't tell a computer
/// that is off from a network path that is down (CDXC:RemoteMachines 2026-12-17 above).
pub const UNREACHABLE_HINT: &str = "Check that both computers are on and online, and that Tailscale or your VPN is running on both if you use one.";

/// The card, while the session's computer is offline or a message to it got no answer.
pub fn notice(state: &ChatState, context: &ChatContext) -> Option<ComputerNotice> {
    let computer = remote(state)?;
    let name = name(state);
    if computer.offline && state.session.computer.retrying {
        return Some(ComputerNotice {
            title: format!("Connecting to {name}\u{2026}"),
            checking: true,
            ..ComputerNotice::default()
        });
    }
    if computer.offline {
        return Some(ComputerNotice {
            title: if computer.setup_problem {
                format!("Can't connect to {name}")
            } else {
                format!("Can't reach {name}")
            },
            detail: computer
                .last_seen_ms
                .map(|seen| format!("last seen {}", ago(context.now_ms, seen))),
            checking: false,
            hint: (!computer.setup_problem).then(|| UNREACHABLE_HINT.to_string()),
            age: computer.last_seen_ms.map(|seen| {
                ago(context.now_ms, seen)
                    .trim_end_matches(" ago")
                    .to_string()
            }),
        });
    }
    state
        .session
        .computer
        .checking_since_ms
        .map(|_| ComputerNotice {
            title: format!("{name} isn't answering"),
            detail: Some("checking\u{2026}".to_string()),
            checking: true,
            hint: None,
            age: None,
        })
}

/// The held messages, drawn in the transcript like a message waiting in the queue, with "Will send
/// when Windows PC is back" under them and Cancel.
pub fn held_as_pending(state: &ChatState) -> Vec<PendingSend> {
    if state.session.computer.held.is_empty() {
        return Vec::new();
    }
    let name = name(state);
    state
        .session
        .computer
        .held
        .iter()
        .map(|held| PendingSend {
            id: format!("held:{}", held.id),
            queued_prompt_id: None,
            startup_delivery: Some(StartupDelivery {
                prompt_id: held.id.clone(),
                state: "held".to_string(),
                error_message: None,
                wait_reason: Some(if held.sending {
                    format!("Sending to {name}\u{2026}")
                } else {
                    format!("Sends when {name} is back.")
                }),
                slow_start: None,
            }),
            text: held.text.clone(),
            image_paths: held.image_paths.clone(),
            sent_at_ms: held.held_at_ms,
            after_message_id: None,
            after_message_timestamp: Some(held.held_at_ms),
            matching_occurrence: None,
            matching_after_timestamp: None,
            sent_while_working: false,
            shell_command: false,
            left_queue_at_ms: None,
            awaiting_attachments: false,
            card: None,
        })
        .collect()
}

fn computer_params(state: &ChatState) -> Value {
    let computer = remote(state);
    json!({
        "serverId": computer.and_then(|computer| computer.server_id.clone()),
        "machineId": computer.and_then(|computer| computer.machine_id.clone()),
        "computerName": name(state),
    })
}

fn changed_rows(state: &mut ChatState) {
    state.messages.new_composition_identity();
    state.core.request_publish();
}

/// Whether the host knows that the computer takes a message once, however often it goes there
/// under its id ([`SessionComputer::send_wait_ms`]).
fn takes_an_id_once(state: &ChatState) -> bool {
    remote(state).is_some_and(|computer| computer.send_wait_ms.is_some())
}

/// Whether this device keeps a message with an id when nothing else can hold it.
pub(crate) fn keeps_here(state: &ChatState) -> bool {
    remote(state).is_some_and(|computer| computer.keeps_sends)
}

pub(crate) fn keeps(state: &ChatState, unsent: &UnsentSend) -> bool {
    keeps_here(state) && unsent.send_request_id.is_some()
}

/// The pairing a message written now is for.
pub(crate) fn pairing(state: &ChatState) -> Option<String> {
    remote(state).and_then(|computer| computer.pairing.clone())
}

/// Whether the chat's computer is the one a message was written for, by the pairing it remembers.
/// One that doesn't know its pairing is not for a computer that has one.
///
/// CDXC:SessionChat 2027-01-01 WHY:
/// A kept message remembers its pairing, on the device's record too, and goes by itself only under
/// that one. Under another one it stays in the chat as "Not sent", and the person decides.
pub(crate) fn is_its_computer(state: &ChatState, written_for: Option<&str>) -> bool {
    remote(state).is_none_or(|computer| wrote_for(computer, written_for))
}

fn wrote_for(computer: &SessionComputer, written_for: Option<&str>) -> bool {
    match &computer.pairing {
        Some(pairing) => written_for == Some(pairing.as_str()),
        // Hosts that keep nothing themselves don't tell.
        None => !computer.keeps_sends,
    }
}

/// The computer is there under another pairing than the one a kept message was written under: the
/// message stays as "Not sent". Until then it waits, since the host may go back to the pairing
/// before, when a try at another address of the same computer finds nothing there.
fn leave_to_person(state: &mut ChatState) {
    let reason = crate::composer::delivery_words::set_up_again(&name(state));
    let computer = state.session.computer.computer.as_ref();
    let Some(computer) = computer.filter(|computer| computer.remote && can_go(computer)) else {
        return;
    };
    let mut left = false;
    for unsent in &mut state.composer.unsent {
        if unsent.waits && !wrote_for(computer, unsent.pairing.as_deref()) {
            unsent.waits = false;
            if let Some(row) = unsent.echo.startup_delivery.as_mut() {
                row.error_message = Some(format!("Not sent. {reason}"));
            }
            left = true;
        }
    }
    if left {
        changed_rows(state);
    }
}

/// Whether a kept message could go now. Until the host knows that the computer takes an id once,
/// nothing goes by itself.
fn can_go(computer: &SessionComputer) -> bool {
    !computer.offline && computer.send_wait_ms.is_some()
}

/// Whether this device keeps messages for the computer.
pub(crate) fn keeps_earlier(state: &ChatState) -> bool {
    state.composer.unsent.iter().any(|unsent| unsent.waits)
}

/// Whether a message sent at `sent_at_ms` still goes by itself from this device.
pub(crate) fn still_keeps(sent_at_ms: i64, now: i64) -> bool {
    now - sent_at_ms < KEPT_FOR_MS
}

/// What a kept message's row says: the same as one held on another computer.
pub(crate) fn kept_delivery(state: &ChatState, echo_id: &str) -> StartupDelivery {
    StartupDelivery {
        prompt_id: format!("{KEPT_PREFIX}{echo_id}"),
        state: "held".to_string(),
        error_message: None,
        wait_reason: Some(format!("Sends when {} is back.", name(state))),
        slow_start: None,
    }
}

/// Cancel on a kept message: it goes nowhere any more, and its words are the chat box's again.
/// `None` for a row that is no kept one.
pub(crate) fn cancel_kept(
    state: &mut ChatState,
    context: &ChatContext,
    prompt_id: &str,
) -> Option<Vec<Effect>> {
    let echo_id = prompt_id.strip_prefix(KEPT_PREFIX)?;
    let mut unsent = state.composer.unsent.iter_mut();
    let mut never_left = None;
    // Until the computer has answered whether it has the message already, it is one that waits for
    // the person (`composer/arrived.rs`).
    if let Some(unsent) = unsent.find(|unsent| unsent.echo.id == echo_id) {
        if unsent.waits && unsent.pictures_at_ms.is_some() {
            state.session.computer.try_kept_at_ms = 0.0;
        }
        unsent.waits = false;
        never_left = (unsent.send_request_id.clone()).filter(|_| !unsent.uncertain);
    }
    changed_rows(state);
    let row = format!(
        "{}{echo_id}",
        crate::composer::delivery::UNSENT_PROMPT_PREFIX
    );
    let effects = crate::composer::delivery::edit_unsent(state, context, &row);
    if let Some(id) = never_left {
        crate::composer::arrived::refuse_later(state, &id);
    }
    Some(effects)
}

/// A new message is about to leave: what is kept for the computer goes ahead of it, and so does
/// what an earlier run of this chat left on its way.
pub(crate) fn kept_go_first(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    crate::composer::unsend::keep_left_over(state, context);
    state.session.computer.try_kept_at_ms = 0.0;
    settle_kept(state, context)
}

/// The computer is there, and another one still holds messages for it: those go first, one by one.
/// In a chat that was just opened it may, until its list is read.
fn watch_held(state: &mut ChatState, context: &ChatContext) {
    let may_hold = !state.session.computer.list_read && keeps_earlier(state);
    let waits =
        (holds_earlier(state) || may_hold) && !holds_sends(state) && takes_an_id_once(state);
    let computer = &mut state.session.computer;
    if waits {
        let starts = computer.held_still_since_ms.is_none();
        computer.held_still_since_ms.get_or_insert(context.now_ms);
        // Its first list got no answer, and nobody knew then that a message would wait for it.
        if starts && !computer.list_read && !list_out(computer) {
            arm_poll(state, context);
        }
    } else if computer.held_still_since_ms.take().is_some() {
        // The last one went, or the computer is away again.
        computer.try_kept_at_ms = 0.0;
    }
    let hangs = list_out(&state.session.computer) && held_go_first(state, context).is_some();
    let timers = &mut state.core.timers;
    if hangs {
        timers.arm_once(TIMER_LIST_AGAIN, context.now_ms, LIST_AGAIN_MS);
    } else {
        timers.cancel(TIMER_LIST_AGAIN);
    }
}

/// Until when messages sent from here wait for the ones another computer holds, if they do. That
/// one may be out of reach itself, so only for a while ([`BEHIND_HELD_MS`]).
fn held_go_first(state: &ChatState, context: &ChatContext) -> Option<f64> {
    let since = state.session.computer.held_still_since_ms?;
    Some(since + BEHIND_HELD_MS).filter(|until| context.now_ms < *until)
}

/// Whether a new message waits behind the ones another computer holds.
pub(crate) fn held_ahead(state: &ChatState, context: &ChatContext) -> bool {
    holds_earlier(state)
        && (state.session.computer.held_still_since_ms.is_none()
            || held_go_first(state, context).is_some())
}

/// Do not wait out an earlier upload retry delay once the picture record is durable.
pub(crate) fn pictures_changed(state: &mut ChatState) {
    state.session.computer.try_kept_at_ms = 0.0;
}

/// The messages this device keeps: they go once the computer can be reached, and after a day they
/// are the chat box's again.
fn settle_kept(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    leave_to_person(state);
    watch_held(state, context);
    let Some(computer) = remote(state).filter(|_| keeps_earlier(state)) else {
        return Vec::new();
    };
    let there = can_go(computer);
    if !computer.keeps_sends {
        // It is too old for that: the person decides, by the row's Retry.
        for unsent in &mut state.composer.unsent {
            unsent.waits = false;
        }
        changed_rows(state);
        return Vec::new();
    }
    let mut effects = Vec::new();
    let now = context.now_millis();
    let kept = state.composer.unsent.iter().filter(|unsent| unsent.waits);
    let over: Vec<(String, i64)> = kept
        .filter(|unsent| !still_keeps(unsent.echo.sent_at_ms, now))
        .map(|unsent| {
            (
                format!("{KEPT_PREFIX}{}", unsent.echo.id),
                now - unsent.echo.sent_at_ms,
            )
        })
        .collect();
    if !over.is_empty() {
        let words = format!("Not sent: {} was offline for a day.", name(state));
        state.core.fail(words, Some("heldReturned".to_string()));
    }
    // The host puts one that comes back right after another behind it.
    for (id, _) in &over {
        effects.extend(cancel_kept(state, context, id).unwrap_or_default());
    }
    // The computer may have got one all the same, by a call without an answer or as its own copy
    // from the time of the Unsend, and once it can be asked it has forgotten that.
    let in_doubt = (over.iter()).any(|(_, age_ms)| *age_ms >= KNOWN_FOR_MS) || !reachable(state);
    let said = (effects.iter()).any(|effect| matches!(effect, Effect::Toast { .. }));
    if !over.is_empty() && in_doubt && !said {
        effects.push(crate::composer::arrived::may_have_it(state));
    }
    let behind = held_go_first(state, context);
    let ready = there
        && !state.composer.unsend.picture_checkpoint
        && !(state.composer.unsend.recovering_pictures()
            && crate::composer::kept_pictures::waiting(state));
    if ready && behind.is_none() && context.now_ms >= state.session.computer.try_kept_at_ms {
        state.session.computer.try_kept_at_ms = context.now_ms + KEPT_TRY_MS;
        let due = state
            .composer
            .unsent
            .iter()
            .filter(|row| row.waits)
            .filter_map(|row| row.pictures_at_ms)
            .max();
        if let Some(due) = due.filter(|due| *due > now) {
            state.session.computer.try_kept_at_ms = due as f64;
        } else if let Some(upload) = crate::composer::kept_pictures::upload(state) {
            effects.push(upload);
        } else {
            effects.extend(crate::composer::delivery::send_kept(state, context));
        }
    }
    let kept = state.composer.unsent.iter().filter(|unsent| unsent.waits);
    let mut next = kept
        .map(|unsent| (unsent.echo.sent_at_ms + KEPT_FOR_MS) as f64)
        .fold(f64::INFINITY, f64::min);
    if ready && next.is_finite() {
        let at = state.session.computer.try_kept_at_ms;
        next = next.min(behind.map_or(at, |until| at.max(until)));
    }
    let timers = &mut state.core.timers;
    if next.is_finite() {
        timers.arm(TIMER_KEPT, context.now_ms, (next - context.now_ms).max(0.0));
    } else {
        timers.cancel(TIMER_KEPT);
    }
    effects
}

/// Holds one message: drawn at once, and handed to this computer's gxserver.
pub(crate) fn hold(
    state: &mut ChatState,
    context: &ChatContext,
    mut unsent: UnsentSend,
    past_held: bool,
) -> Vec<Effect> {
    unsent.waits = keeps(state, &unsent);
    if !is_its_computer(state, unsent.pairing.as_deref()) {
        return stay(state, context, unsent);
    }
    let computer = &mut state.session.computer;
    // Taken back once under this id and sent again: from here on it is wanted.
    let mut unsure = computer.unsure_holds.iter_mut();
    if let Some(note) = unsure.find(|note| Some(&note.id) == unsent.send_request_id.as_ref()) {
        note.revoked = false;
    }
    // Behind one that is kept here, so that the order holds. Another computer would give a paused
    // one to the agent, and this device knows how to put it into the queue as it is.
    let sent_ms_ago = context.now_millis() - unsent.echo.sent_at_ms;
    let stays = unsent.paused || keeps_earlier(state) || sent_ms_ago > HANDED_ON_FOR_MS;
    if unsent.waits && stays {
        return keep_here(state, context, unsent);
    }
    let computer = &mut state.session.computer;
    computer.local_counter += 1;
    let local_id = format!("{HELD_PREFIX}local-{}", computer.local_counter);
    computer.held.push(HeldMessage {
        id: local_id.clone(),
        text: unsent.text.clone(),
        image_paths: unsent.image_paths.clone(),
        held_at_ms: context.now_millis(),
        sending: false,
        send_request_id: unsent.send_request_id.clone(),
        tried: unsent.uncertain,
    });
    computer.checking_since_ms = None;
    computer.holds.push(Hold {
        request: None,
        local_id,
        unsent,
        past_held,
        arrived: false,
    });
    state.core.timers.cancel(TIMER_CHECK);
    changed_rows(state);
    ask_to_hold(state, context)
}

/// A message that was written under another pairing goes nowhere: this device keeps it, or it is
/// "Not sent" in the chat.
fn stay(state: &mut ChatState, context: &ChatContext, unsent: UnsentSend) -> Vec<Effect> {
    if unsent.waits {
        return keep_here(state, context, unsent);
    }
    let reason = crate::composer::delivery_words::set_up_again(&name(state));
    crate::composer::delivery::keep_away(state, unsent, &reason);
    Vec::new()
}

/// Asks another computer to hold the next message, one after the other: it sends them in the order
/// they came, and two calls at once can change places on their way.
fn ask_to_hold(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    loop {
        let computer = &mut state.session.computer;
        let held = &computer.held;
        let row = |hold: &Hold| held.iter().position(|held| held.id == hold.local_id);
        // One taken back before it left is not asked for, and one taken back after that holds up
        // nobody.
        (computer.holds).retain(|hold| hold.request.is_some() || row(hold).is_some());
        let mut wanted = computer.holds.iter().enumerate();
        let Some((at, row)) = wanted.find_map(|(at, hold)| Some((at, row(hold)?))) else {
            break;
        };
        let next = &computer.holds[at];
        if next.request.is_some() {
            break;
        }
        let (waits, pairing) = (next.unsent.waits, next.unsent.pairing.clone());
        if !is_its_computer(state, pairing.as_deref()) {
            let computer = &mut state.session.computer;
            computer.held.remove(row);
            let unsent = computer.holds.remove(at).unsent;
            changed_rows(state);
            effects.extend(stay(state, context, unsent));
            continue;
        }
        // Behind one that is kept here since.
        if waits && keeps_earlier(state) {
            let computer = &mut state.session.computer;
            computer.held.remove(row);
            let unsent = computer.holds.remove(at).unsent;
            changed_rows(state);
            effects.extend(keep_here(state, context, unsent));
            continue;
        }
        let mut params = computer_params(state);
        let request_id = state.core.allocate_request_id();
        let next = &mut state.session.computer.holds[at];
        next.request = Some(request_id);
        params["text"] = json!(next.unsent.text);
        if !next.unsent.image_paths.is_empty() {
            params["imagePaths"] = json!(next.unsent.image_paths);
        }
        if let Some(id) = &next.unsent.send_request_id {
            params["sendRequestId"] = json!(id);
        }
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::HoldSessionChatSend,
            params: Box::new(params),
        });
    }
    effects
}

/// This device keeps the message until the computer is there.
fn keep_here(state: &mut ChatState, context: &ChatContext, unsent: UnsentSend) -> Vec<Effect> {
    state.session.computer.checking_since_ms = None;
    // It was tried just now, or the computer is known to be away: the next sign lets it go. Behind
    // what another computer holds nothing was tried, and that wait has its own end.
    if held_go_first(state, context).is_none() {
        state.session.computer.try_kept_at_ms = context.now_ms + KEPT_TRY_MS;
    }
    let reason = crate::composer::delivery_words::cant_reach(&name(state));
    crate::composer::delivery::keep_here(state, unsent, &reason);
    settle_kept(state, context)
}

/// The messages that wait for an answer whether another computer holds them, for this device's
/// record (`composer/unsend.rs`): until then nothing else has them.
pub(crate) fn holding(state: &ChatState) -> impl Iterator<Item = &UnsentSend> {
    let computer = &state.session.computer;
    computer
        .holds
        .iter()
        .filter(move |hold| computer.held.iter().any(|held| held.id == hold.local_id))
        .map(|hold| &hold.unsent)
}

/// Whether a message sent before `sent_at_ms` waits for the answer whether another computer holds
/// it, and is kept here otherwise. Nothing goes past it meanwhile.
pub(crate) fn hands_over_earlier(state: &ChatState, sent_at_ms: i64) -> bool {
    holding(state).any(|unsent| unsent.waits && unsent.echo.sent_at_ms <= sent_at_ms)
}

/// The computer itself has the message after all: nothing needs to hold it for it any more.
pub(crate) fn arrived(state: &mut ChatState, send_request_id: &str) -> Vec<Effect> {
    unwanted(state, Some(send_request_id));
    for hold in &mut state.session.computer.holds {
        hold.arrived |= hold.unsent.send_request_id.as_deref() == Some(send_request_id);
    }
    let held = &mut state.session.computer.held;
    let Some(at) = held
        .iter()
        .position(|held| held.send_request_id.as_deref() == Some(send_request_id))
    else {
        return Vec::new();
    };
    let held = held.remove(at);
    changed_rows(state);
    // A hold still on its way is cancelled once it answers (`settle_call`).
    if held.id.starts_with(&format!("{HELD_PREFIX}local-")) {
        return Vec::new();
    }
    vec![cancel_call(
        state,
        held.id,
        held.send_request_id,
        None,
        false,
    )]
}

/// The hold of a message got no answer, so the computer that was asked may have it: its list is
/// read until it says so.
fn doubt_hold(state: &mut ChatState, context: &ChatContext, id: Option<&str>, revoked: bool) {
    let Some(id) = id else {
        return;
    };
    let unsure = &mut state.session.computer.unsure_holds;
    unsure.retain(|hold| hold.id != id);
    unsure.push(UnsureHold {
        id: id.to_string(),
        lists: LISTS_UNTIL_SURE,
        look_at_ms: context.now_ms,
        revoked,
    });
    arm_poll(state, context);
}

/// The app was closed while the words of this message went back to the chat box: another computer
/// that holds it still is to let it go, and the chat's own is to refuse it.
pub(crate) fn was_taken_back(state: &mut ChatState, context: &ChatContext, id: &str) {
    if !id.is_empty() {
        doubt_hold(state, context, Some(id), true);
        crate::composer::arrived::refuse_later(state, id);
    }
}

/// The app was closed while another computer was asked to hold the message: it may do so.
pub(crate) fn may_be_held(state: &mut ChatState, context: &ChatContext, id: Option<&str>) {
    doubt_hold(state, context, id, false);
}

/// If another computer may hold the message, that copy comes off hold when the list shows it.
/// Whether one may.
pub(crate) fn unwanted(state: &mut ChatState, id: Option<&str>) -> bool {
    let unsure = &mut state.session.computer.unsure_holds;
    let hold = unsure.iter_mut().find(|hold| Some(hold.id.as_str()) == id);
    hold.map(|hold| hold.revoked = true).is_some()
}

/// The reader took the message back: a copy on hold would go out hours later.
pub(crate) fn revoke_hold(state: &mut ChatState, id: Option<&str>) -> Vec<Effect> {
    if unwanted(state, id) {
        read_held(state)
    } else {
        Vec::new()
    }
}

/// Whether this chat is sending a message under this id, or having it held.
fn on_its_way(state: &ChatState, id: &str) -> bool {
    let composer = &state.composer;
    let sends = composer.submitting.iter().chain(&composer.waiting);
    sends
        .map(|submission| &submission.send_request_id)
        .chain(holding(state).map(|unsent| &unsent.send_request_id))
        .any(|used| used.as_deref() == Some(id))
}

/// Whether a message goes under this id again, or waits on hold under it: then it is no longer one
/// that was taken back.
pub(crate) fn goes_under(state: &ChatState, id: &str) -> bool {
    let rows = state.composer.unsent.iter();
    let held = state.session.computer.held.iter();
    on_its_way(state, id)
        || (rows.map(|row| &row.send_request_id))
            .chain(held.map(|held| &held.send_request_id))
            .any(|used| used.as_deref() == Some(id))
}

/// Cancel on a held message (the queue's Remove for a [`HELD_PREFIX`] id): it is taken off hold
/// and its text goes back to the chat box.
pub fn cancel(state: &mut ChatState, id: &str) -> Vec<Effect> {
    let computer = &mut state.session.computer;
    let Some(index) = computer.held.iter().position(|held| held.id == id) else {
        return Vec::new();
    };
    if computer.held[index].sending {
        return Vec::new();
    }
    let held = computer.held.remove(index);
    changed_rows(state);
    let send_id = held.send_request_id;
    let mut effects = vec![restore(state, held.text, send_id.clone())];
    if held.tried {
        effects.extend(took_back(state, send_id.as_deref()));
    } else if let Some(id) = send_id.as_deref().filter(|_| keeps_here(state)) {
        crate::composer::arrived::refuse_later(state, id);
    }
    // A hold still on its way to gxserver is cancelled once it answers (`settle`).
    if held.id.starts_with(&format!("{HELD_PREFIX}local-")) {
        return effects;
    }
    effects.push(cancel_call(state, held.id, send_id, None, true));
    effects
}

/// The hold of this message whose call is still out although its row is gone: the reader took the
/// message back, or it arrived. The list can show it before that call answers.
fn withdrawn(state: &ChatState, id: Option<&str>) -> Option<usize> {
    let id = id.filter(|id| !goes_under(state, id))?;
    let computer = &state.session.computer;
    computer.holds.iter().position(|hold| {
        hold.unsent.send_request_id.as_deref() == Some(id)
            && !(computer.held.iter()).any(|held| held.id == hold.local_id)
    })
}

/// The reader knows what became of this message: the answer to its Cancel does not say it again.
pub(crate) fn told(state: &mut ChatState, id: &str) {
    for cancel in &mut state.session.computer.cancels {
        cancel.pressed &= cancel.send_request_id.as_deref() != Some(id);
    }
    // And so does the cancel that follows a hold which is still out.
    for hold in &mut state.session.computer.holds {
        hold.arrived |= hold.unsent.send_request_id.as_deref() == Some(id);
    }
}

/// The reader has the words of a message back that may reach the agent all the same.
fn took_back(state: &mut ChatState, id: Option<&str>) -> Vec<Effect> {
    match id {
        // Unless it goes again already.
        Some(id) if !goes_under(state, id) => crate::composer::arrived::take_back(state, id),
        _ => Vec::new(),
    }
}

/// Whether `outcome` came from the computer that holds messages, so it says nothing about whether
/// the chat's own is there. On the desktop that is Ghostex's service on this computer, whose answer
/// does say that the service is there; a phone (`send_wait_ms`) asks another computer.
pub(crate) fn from_holder(state: &ChatState, request_id: u64, outcome: &RpcOutcome) -> bool {
    let computer = &state.session.computer;
    let phone = remote(state).is_some_and(|computer| computer.send_wait_ms.is_some());
    if matches!(outcome, RpcOutcome::Ok { .. }) && !phone {
        return false;
    }
    computer.lists.contains(&request_id)
        || computer
            .holds
            .iter()
            .any(|hold| hold.request == Some(request_id))
        || (computer.cancels.iter()).any(|cancel| cancel.request == request_id)
}

fn cancel_call(
    state: &mut ChatState,
    held_id: String,
    send_request_id: Option<String>,
    returned: Option<String>,
    pressed: bool,
) -> Effect {
    let request_id = state.core.allocate_request_id();
    let params = json!({ "id": held_id });
    state.session.computer.cancels.push(Cancel {
        request: request_id,
        held_id,
        send_request_id,
        returned,
        pressed,
    });
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::CancelHeldSessionChatSend,
        params: Box::new(params),
    }
}

/// Another computer could not deliver a message for a day, or not at all. Its own computer may have
/// it all the same, from a call without an answer or as its own copy: it is asked, and refuses it
/// from then on.
fn came_back(state: &mut ChatState, text: String, send_request_id: Option<String>) -> Effect {
    let id = send_request_id.clone();
    let effect = restore(state, text, send_request_id);
    if let Some(id) = id.filter(|id| !goes_under(state, id)) {
        crate::composer::arrived::refuse_later(state, &id);
    }
    effect
}

/// The text goes back to the chat box, the way a refused send's does. A first copy may have reached
/// the computer: sent again unchanged, it is the same message.
fn restore(state: &mut ChatState, text: String, send_request_id: Option<String>) -> Effect {
    let id = send_request_id.as_deref().unwrap_or_default();
    crate::composer::unsend::hand_to_box(state, id, &text);
    state.composer.failed_send = send_request_id.map(|send_request_id| FailedSend {
        text: text.clone(),
        mode: SubmissionMode::Send,
        send_request_id,
    });
    Effect::HostAction {
        action: "submissionFailed".to_string(),
        params: Box::new(json!({ "method": "send", "text": text })),
    }
}

/// Whether an answer with the newest list is still to come.
fn list_out(computer: &ComputerState) -> bool {
    (computer.lists.last()).is_some_and(|newest| *newest > computer.lists_over)
}

fn read_held(state: &mut ChatState) -> Vec<Effect> {
    if list_out(&state.session.computer) {
        return Vec::new();
    }
    ask_for_list(state)
}

fn ask_for_list(state: &mut ChatState) -> Vec<Effect> {
    if remote(state).is_none() {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    state.session.computer.lists.push(request_id);
    let mut params = computer_params(state);
    params["computerName"] = Value::Null;
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ListHeldSessionChatSends,
        params: Box::new(params),
    }]
}

/// The host's news about the computer.
pub fn changed(
    state: &mut ChatState,
    context: &ChatContext,
    computer: Option<SessionComputer>,
) -> Vec<Effect> {
    count_anew(state, context, false);
    let first = state.session.computer.computer.is_none();
    let was_offline = holds_sends(state);
    let answered_before = remote(state).and_then(|computer| computer.answered_at_ms);
    let took_ids = takes_an_id_once(state);
    if state.session.computer.computer == computer {
        return Vec::new();
    }
    state.session.computer.computer = computer;
    state.core.request_publish();
    if keeps_earlier(state) {
        // Their rows name the computer.
        state.messages.new_composition_identity();
    }
    let mut effects = Vec::new();
    if !holds_sends(state) {
        state.session.computer.offline_since_ms = None;
    } else if first {
        state.session.computer.offline_since_ms =
            remote(state).and_then(|computer| computer.last_seen_ms);
    } else if !was_offline {
        state.session.computer.offline_since_ms = Some(context.now_ms);
        if let Some(wait) = remote(state).and_then(|computer| computer.send_wait_ms) {
            state.core.timers.arm(TIMER_SEND_WAIT, context.now_ms, wait);
        }
    }
    if !holds_sends(state) {
        state.session.computer.retrying = false;
        state.core.timers.cancel(TIMER_RETRY);
    }
    if remote(state).is_none() {
        state.session.computer.checking_since_ms = None;
        return effects;
    }
    let answered = remote(state)
        .and_then(|computer| computer.answered_at_ms)
        .zip(state.session.computer.checking_since_ms)
        .is_some_and(|(answered, since)| answered >= since);
    if answered {
        state.session.computer.checking_since_ms = None;
    }
    if holds_sends(state) {
        state.session.computer.checking_since_ms = None;
        // A message still waiting on the dead link is held instead (Q1838): a send keeps its id,
        // so a copy that did reach the computer is answered there from the first attempt.
        if !may_try(state, context) {
            effects.extend(crate::composer::send::hold_in_flight(state, context));
        }
    }
    let gave_sign = remote(state)
        .and_then(|computer| computer.answered_at_ms)
        .is_some_and(|at| answered_before.is_none_or(|before| at > before));
    let there = if holds_sends(state) {
        gave_sign && may_try(state, context)
    } else {
        gave_sign || was_offline
    };
    // What is kept waits for either: the computer is there, or it is known now to take an id once.
    if there || (!took_ids && takes_an_id_once(state)) {
        state.session.computer.try_kept_at_ms = 0.0;
    }
    if there && takes_an_id_once(state) {
        effects.extend(is_there(state, context));
    }
    // The first news, and every return, shows what this computer still holds for it.
    if first || (was_offline && !holds_sends(state)) {
        effects.extend(read_held(state));
    }
    effects
}

/// The computer is there again, as far as the host can tell: a message waiting for its next try goes
/// now. A call that is still out may be on the connection before this one: when it breaks off, the
/// message goes again at once ([`broke_off`]).
///
/// CDXC:SessionChat 2026-12-31 WHY:
/// The host notices only at its next look at the list that a computer is gone. Until then the chat
/// does not count it as offline, so its return was no news here, and a message waited out its own
/// step, up to 15 s, on a connection that was already back.
fn is_there(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    state.session.computer.there_while_out = crate::composer::send::delivering(state);
    crate::composer::send::go_again(state, context)
}

/// A call of the head message leaves: a sign from before says nothing about it, also when it was
/// given during the message ahead of this one.
pub(crate) fn new_call(state: &mut ChatState) {
    state.session.computer.there_while_out = false;
}

/// Whether the head message's call, which just broke off, goes again at once: the computer gave a
/// sign while it was out. Each sign is good for one such try.
pub(crate) fn broke_off(state: &mut ChatState) -> bool {
    std::mem::take(&mut state.session.computer.there_while_out)
}

/// A delivering call left for the computer: check it if no answer comes in time.
pub fn arm_check(state: &mut ChatState, context: &ChatContext) {
    if remote(state).is_some_and(|computer| !computer.offline) {
        state
            .core
            .timers
            .arm(TIMER_CHECK, context.now_ms, CHECK_AFTER_MS);
    }
}

/// Family a's settle for the computer: its calls' answers and its two timers.
pub fn settle(state: &mut ChatState, event: &Event, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    crate::composer::unsend::record_written(state, event, context);
    count_anew(
        state,
        context,
        matches!(event, Event::Visibility { shown: true }),
    );
    if state.core.timer_fired(TIMER_CHECK) {
        if crate::composer::send::delivering(state) && !holds_sends(state) {
            state.session.computer.checking_since_ms = Some(context.now_ms);
            state.core.request_publish();
            effects.push(Effect::HostAction {
                action: "checkComputer".to_string(),
                params: Box::new(json!({})),
            });
        }
    } else if state.session.computer.checking_since_ms.is_some()
        && !crate::composer::send::delivering(state)
    {
        // The message was answered after all.
        state.session.computer.checking_since_ms = None;
        state.core.request_publish();
    }
    if state.core.timer_fired(TIMER_SEND_WAIT) && holds_sends(state) && !may_try(state, context) {
        effects.extend(crate::composer::send::end_wait(state, context));
    }
    if state.core.timer_fired(TIMER_RETRY) {
        state.session.computer.retrying = false;
        state.core.request_publish();
    }
    if state.core.timer_fired(TIMER_HELD_POLL) {
        effects.extend(read_held(state));
    }
    if state.core.timer_fired(TIMER_LIST_AGAIN) {
        effects.extend(ask_for_list(state));
    }
    effects.extend(settle_kept(state, context));
    if let Event::RpcSettled {
        request_id,
        outcome,
    } = event
    {
        effects.extend(settle_call(state, *request_id, outcome, context));
    }
    effects.extend(crate::composer::arrived::settle(state, event, context));
    effects
}

fn settle_call(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
    context: &ChatContext,
) -> Vec<Effect> {
    let computer = &mut state.session.computer;
    let asked = |hold: &Hold| hold.request == Some(request_id);
    if let Some(at) = computer.holds.iter().position(asked) {
        let hold = computer.holds.remove(at);
        let mut effects = settle_hold(state, context, hold, outcome);
        effects.extend(ask_to_hold(state, context));
        return effects;
    }
    if let Some(at) = computer.lists.iter().position(|id| *id == request_id) {
        computer.lists.remove(at);
        let result = match outcome {
            RpcOutcome::Ok { result } => result,
            RpcOutcome::Err { code, .. } => {
                // A computer too old for the question holds nothing.
                computer.list_read |= !unanswered(code.as_deref());
                // Read again by itself; whatever was pressed is not refused by it.
                state.core.claim_refusal();
                arm_poll(state, context);
                return settle_kept(state, context);
            }
        };
        if request_id <= computer.lists_over {
            arm_poll(state, context);
            return settle_kept(state, context);
        }
        computer.lists_over = request_id;
        computer.list_read = true;
        let before = state.session.computer.held.clone();
        let mut effects = adopt_list(state, result, context);
        let computer = &mut state.session.computer;
        let still = |held: &HeldMessage| computer.held.iter().any(|now| now.id == held.id);
        if !before.iter().all(still) {
            let since = &mut computer.held_still_since_ms;
            *since = since.map(|_| context.now_ms);
        }
        effects.extend(settle_kept(state, context));
        return effects;
    }
    if let Some(at) = (computer.cancels.iter()).position(|cancel| cancel.request == request_id) {
        let cancel = computer.cancels.remove(at);
        let taken_off = matches!(outcome, RpcOutcome::Ok { result } if result["cancelled"] == true);
        if taken_off {
            computer.taken_off.push(cancel.held_id.clone());
            let over = computer.taken_off.len().saturating_sub(TAKEN_OFF_KEPT);
            computer.taken_off.drain(..over);
            // Sent again meanwhile, and that hold got the copy this cancel took off.
            let again = (computer.held.iter()).position(|held| held.id == cancel.held_id);
            if let Some(at) = again {
                let held = computer.held.remove(at);
                changed_rows(state);
                return vec![restore(state, held.text, held.send_request_id)];
            }
        }
        match outcome {
            // Without a text another device of the user took the words first.
            RpcOutcome::Ok { result } if cancel.returned.is_some() => {
                let id = cancel.send_request_id.as_deref().unwrap_or_default();
                crate::composer::unsend::not_handed(state, id);
                if let Some(text) = result["text"].as_str() {
                    let text = text.to_string();
                    return vec![came_back(state, text, cancel.send_request_id)];
                }
            }
            // It is not on hold any more, so it went, or goes now.
            RpcOutcome::Ok { .. } if cancel.pressed && !taken_off => {
                return took_back(state, cancel.send_request_id.as_deref());
            }
            // It may be on hold still, or again once the delivery that runs now has failed.
            RpcOutcome::Err { code, .. }
                if cancel.returned.is_some()
                    || unanswered(code.as_deref())
                    || code.as_deref() == Some("heldSendInProgress") =>
            {
                state.core.claim_refusal();
                let id = cancel.send_request_id.as_deref();
                let wanted = id.is_some_and(|id| goes_under(state, id));
                doubt_hold(state, context, id, !wanted);
                // If it did come off there, these are the only words left of it.
                if let Some(text) = cancel.returned {
                    return vec![came_back(state, text, cancel.send_request_id)];
                }
                if cancel.pressed {
                    return took_back(state, cancel.send_request_id.as_deref());
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

/// The answer to a message's hold.
fn settle_hold(
    state: &mut ChatState,
    context: &ChatContext,
    mut hold: Hold,
    outcome: &RpcOutcome,
) -> Vec<Effect> {
    if let RpcOutcome::Err { code, .. } = outcome {
        // That computer may have taken it all the same, and give it to the agent.
        hold.unsent.uncertain |= unanswered(code.as_deref());
    }
    let computer = &mut state.session.computer;
    let still_shown = (computer.held.iter()).position(|held| held.id == hold.local_id);
    match (outcome, still_shown) {
        (RpcOutcome::Ok { result }, Some(index)) => {
            if let Some(mut held) = held_of(&result["held"]) {
                held.tried = hold.unsent.uncertain;
                // The same message from before, which its cancel took off meanwhile.
                if computer.taken_off.contains(&held.id) {
                    computer.held.remove(index);
                    return self::hold(state, context, hold.unsent, hold.past_held);
                }
                computer.held[index] = held;
            }
            // A list that is still out may be from before this message was on it.
            let newest = computer.lists.last().copied();
            computer.lists_over = computer.lists_over.max(newest.unwrap_or(0));
            arm_poll(state, context);
            changed_rows(state);
            Vec::new()
        }
        // Cancelled before gxserver answered: take it off hold there too.
        (RpcOutcome::Ok { result }, None) => {
            let id = hold.unsent.send_request_id.as_deref();
            if id.is_some_and(|id| goes_under(state, id)) {
                // Sent again meanwhile: once it is there, this copy is not needed.
                doubt_hold(state, context, id, false);
                return Vec::new();
            }
            let send_id = hold.unsent.send_request_id;
            let pressed = !hold.arrived;
            result["held"]["id"]
                .as_str()
                .map(|id| vec![cancel_call(state, id.to_string(), send_id, None, pressed)])
                .unwrap_or_default()
        }
        (RpcOutcome::Err { code, .. }, None) => {
            state.core.claim_refusal();
            let id = hold.unsent.send_request_id.as_deref();
            if !unanswered(code.as_deref()) {
                return Vec::new();
            }
            if id.is_some_and(|id| goes_under(state, id)) {
                doubt_hold(state, context, id, false);
                return Vec::new();
            }
            doubt_hold(state, context, id, true);
            let mut effects = read_held(state);
            if !hold.arrived {
                effects.extend(took_back(state, id));
            }
            effects
        }
        (RpcOutcome::Err { message, code, .. }, Some(index)) => {
            computer.held.remove(index);
            state.core.claim_refusal();
            changed_rows(state);
            watch_held(state, context);
            let waits = hold.unsent.waits && held_go_first(state, context).is_some();
            // Nothing holds it, and the computer is there: it goes itself, once.
            if !holds_sends(state) && !hold.past_held && !waits {
                if unanswered(code.as_deref()) {
                    let id = hold.unsent.send_request_id.as_deref();
                    doubt_hold(state, context, id, false);
                }
                return crate::composer::delivery::resend(state, context, hold.unsent, true);
            }
            let unheld = matches!(
                code.as_deref(),
                None | Some("noHoldComputer" | "unreachable" | "computerUnreachable")
            );
            let reason = if unheld {
                crate::composer::delivery_words::cant_reach(&name(state))
            } else {
                message.clone()
            };
            if unanswered(code.as_deref()) {
                let id = hold.unsent.send_request_id.as_deref();
                doubt_hold(state, context, id, false);
            }
            let mut unsent = hold.unsent;
            if waits || unheld && unsent.waits {
                return keep_here(state, context, unsent);
            }
            unsent.waits = false;
            crate::composer::delivery::keep_away(state, unsent, &reason);
            Vec::new()
        }
    }
}

fn held_of(value: &Value) -> Option<HeldMessage> {
    Some(HeldMessage {
        id: value["id"].as_str()?.to_string(),
        text: value["text"].as_str().unwrap_or_default().to_string(),
        image_paths: value["imagePaths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        held_at_ms: value["heldAtMs"].as_i64().unwrap_or_default(),
        sending: value["sending"] == true,
        send_request_id: value["sendRequestId"].as_str().map(str::to_string),
        tried: false,
    })
}

/// gxserver's list: the rows to draw, and any message that came back unsent (past its day, or
/// refused by the computer), which goes back to the box with its note.
fn adopt_list(state: &mut ChatState, result: &Value, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    let mut held = Vec::new();
    // Doubtful ones that stay on this list.
    let mut there = Vec::new();
    for row in result["sends"].as_array().into_iter().flatten() {
        let Some(mut message) = held_of(row) else {
            continue;
        };
        let computer = &state.session.computer;
        let mut known = computer.held.iter();
        message.tried = known.any(|held| held.id == message.id && held.tried);
        if computer.taken_off.contains(&message.id) {
            continue;
        }
        let mut cancels = computer.cancels.iter();
        // Shown all the same when it was sent again: the other computer keeps one id for both.
        if cancels.any(|cancel| cancel.held_id == message.id)
            && !computer.held.iter().any(|held| held.id == message.id)
        {
            continue;
        }
        let withdrawn = withdrawn(state, message.send_request_id.as_deref());
        let told = withdrawn
            .map(|at| std::mem::replace(&mut state.session.computer.holds[at].arrived, true));
        match row["returned"].as_str() {
            Some(reason) => {
                let id = message.send_request_id.as_deref();
                let mut unsure = state.session.computer.unsure_holds.iter();
                let revoked = unsure.any(|hold| hold.revoked && Some(hold.id.as_str()) == id)
                    && !id.is_some_and(|id| goes_under(state, id));
                if revoked
                    || told.is_some()
                    || state.session.computer.returned_seen.contains(&message.id)
                {
                    // Its words are in the chat box or were removed; only the cancel got lost.
                    there.extend(message.send_request_id.clone());
                    effects.push(cancel_call(
                        state,
                        message.id,
                        message.send_request_id,
                        None,
                        false,
                    ));
                    continue;
                }
                state
                    .session
                    .computer
                    .returned_seen
                    .push(message.id.clone());
                state
                    .core
                    .fail(reason.to_string(), Some("heldReturned".to_string()));
                // That computer forgets them with this call.
                let id = message.send_request_id.as_deref().unwrap_or_default();
                crate::composer::unsend::hand_to_box(state, id, &message.text);
                effects.push(cancel_call(
                    state,
                    message.id,
                    message.send_request_id,
                    Some(message.text),
                    false,
                ));
            }
            None => {
                if let Some(told) = told {
                    let send_id = message.send_request_id;
                    effects.push(cancel_call(state, message.id, send_id, None, !told));
                    continue;
                }
                if let Some(id) = &message.send_request_id {
                    // This chat draws it as the message it is sending.
                    if on_its_way(state, id) {
                        there.push(id.clone());
                        continue;
                    }
                    let unsure = &mut state.session.computer.unsure_holds;
                    let at = unsure.iter().position(|hold| hold.id == *id);
                    let revoked = at.is_some_and(|at| unsure.remove(at).revoked);
                    if revoked && !goes_under(state, id) {
                        let send_id = message.send_request_id;
                        effects.push(cancel_call(state, message.id, send_id, None, true));
                        continue;
                    }
                    // Its hold got no answer, or an earlier run of this chat never read it.
                    crate::composer::arrived::held_elsewhere(state, id);
                }
                held.push(message);
            }
        }
    }
    state.session.computer.unsure_holds.retain_mut(|hold| {
        if there.contains(&hold.id) {
            hold.lists = LISTS_UNTIL_SURE;
            hold.look_at_ms = context.now_ms;
        } else if context.now_ms >= hold.look_at_ms {
            hold.lists -= 1;
            if hold.lists == 1 {
                hold.look_at_ms = context.now_ms + LAST_LIST_MS;
            }
        }
        hold.lists > 0
    });
    // Rows held on this side whose hold has not answered yet stay drawn.
    let local = format!("{HELD_PREFIX}local-");
    held.extend(
        state
            .session
            .computer
            .held
            .iter()
            .filter(|row| row.id.starts_with(&local))
            .cloned(),
    );
    if state.session.computer.held != held {
        state.session.computer.held = held;
        changed_rows(state);
    }
    arm_poll(state, context);
    effects
}

fn arm_poll(state: &mut ChatState, context: &ChatContext) {
    let computer = &state.session.computer;
    let unsure = computer.unsure_holds.iter();
    let next = unsure
        .map(|hold| hold.look_at_ms)
        .fold(f64::INFINITY, f64::min);
    // Also when the first list was dropped as an older one: there may be more on it.
    let waited_for =
        !computer.list_read && (computer.held_still_since_ms.is_some() || computer.lists_over > 0);
    let wait = if computer.held.is_empty() && !waited_for {
        (next - context.now_ms).max(HELD_POLL_MS)
    } else {
        HELD_POLL_MS
    };
    let timers = &mut state.core.timers;
    if wait.is_finite() {
        timers.arm(TIMER_HELD_POLL, context.now_ms, wait);
    } else {
        timers.cancel(TIMER_HELD_POLL);
    }
}

/// Retry on the card: the host reconnects the computer, and the core reads what it holds again.
pub fn retry(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if holds_sends(state) {
        state.session.computer.retrying = true;
        state
            .core
            .timers
            .arm(TIMER_RETRY, context.now_ms, RETRY_SHOWN_MS);
    }
    state.core.request_publish();
    let mut effects = vec![Effect::HostAction {
        action: "reconnectComputer".to_string(),
        params: Box::new(json!({})),
    }];
    effects.extend(read_held(state));
    effects
}
