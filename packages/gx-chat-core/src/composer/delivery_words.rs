//! What a "Not sent" card says in place of the reason gxserver gave: at most two plain sentences,
//! what happened and what to do, with gxserver's own text kept for the card's Details.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! A refused send's reason is written in about a hundred places in gxserver, for the log, for agents and for people at once, so the card showed lines such as "gxserver restarted while this message was being sent, and the agent's chat does not show it yet. Read the chat; if it never arrived, send it again as a new message." They are reworded here, not only in gxserver, so a chat on another computer whose Ghostex is older reads the same. A reason listed in [`KNOWN`] shows its line there, one that already reads plainly shows as it came, and any other shows [`UNKNOWN`], whose card has a Details button.
//! SEE-ALSO: `composer/delivery_card.rs` (the card), server/src/session_chat_send_requests.rs (the words "restarted while this message was being sent", which other code looks for too).

use crate::composer::delivery_card::plain_reason;

/// Shown for a reason nothing here knows.
pub const UNKNOWN: &str = "Something went wrong while sending this. Try again.";
/// Shown when no reason came at all.
const NO_REASON: &str = "Ghostex couldn't deliver it.";

/// gxserver's reason for a message nobody can tell about, which a move brought along
/// (server/src/joined_chat/handed_over.rs). Its card and its row say "Maybe not received".
pub const MAYBE_NOT_RECEIVED: &str = "The agent stopped before it confirmed this message.";

const MAY_HAVE_ARRIVED: &str =
    "Ghostex can't tell if this arrived. Check the chat, then send it again if it isn't there.";
const RESTARTED: &str = "Ghostex restarted while this message was being sent. Check the chat, then send it again if it isn't there.";
const CLOSED: &str = "This chat was closed somewhere else. Pick another one in the sidebar.";
const NOT_AWAKE: &str =
    "This chat couldn't wake up, so the agent didn't get your message. Try again.";
const WAITED_A_DAY: &str =
    "This chat didn't wake up for a day. Send the message again if you still need it.";
const CLOSED_BEFORE: &str =
    "This chat was closed before the agent got your message. Send it again if you still need it.";
const NOT_RUNNING: &str = "The agent isn't running, so it didn't get your message.";
const NOT_TAKEN: &str = "The agent didn't take your message. Try again.";
const IN_INPUT_BOX: &str =
    "Your message is typed in the agent's input box but wasn't sent. Send it from Terminal view.";
const BUSY: &str = "The agent was busy and couldn't take your message. Try again.";
const SLOW_START: &str = "The agent took too long to start and didn't get your message. Try again.";
const OTHER_TEXT: &str = "The agent's input box already has other text in it. Send or clear it in Terminal view, then try again.";
const NEEDS_ANSWER: &str = "The agent is waiting for your answer. Answer it, then try again.";
const PANEL_OPEN: &str =
    "A panel is open over the agent's input box. Close it in Terminal view, then try again.";
const SWITCHING: &str = "This chat is switching views. Try again in a moment.";
const NOT_SEEN: &str = "Ghostex couldn't see the agent's screen, so nothing was sent. Try again.";
const NOT_RESTARTED: &str = "Ghostex couldn't restart the agent, so it didn't get your message.";
const CHAT_NOT_FOUND: &str =
    "The agent couldn't find its earlier chat, so it didn't get your message.";
const STOPPED: &str = "Sending was stopped. Send the message again if you still need it.";
const TOO_BUSY: &str = "Ghostex was busy and couldn't send this. Try again in a moment.";
const MOVING: &str = "This coordinator is moving to a new chat. Try again in a moment.";
const REFUSED: &str = "The agent refused your message.";
const PICTURE_GONE: &str = "A picture in this message is gone. Add it again, then send.";
const PICTURE_BIG: &str = "A picture in this message is over 64 MB. Use a smaller one.";
const MOVED: &str = "This coordinator moved to a new chat. Send your message there.";

/// A piece of a reason and what the card says for it. The first line that fits wins, so a longer
/// piece stands before a shorter one it holds.
const KNOWN: &[(&str, &str)] = &[
    ("restarted while this message was being sent", RESTARTED),
    (
        "before it could tell whether it went through",
        MAY_HAVE_ARRIVED,
    ),
    ("did not confirm it", MAY_HAVE_ARRIVED),
    ("send stopped unexpectedly", MAY_HAVE_ARRIVED),
    ("message's delivery stopped", MAY_HAVE_ARRIVED),
    (
        "worker stopped before completing the message",
        MAY_HAVE_ARRIVED,
    ),
    ("hours for the session to wake", WAITED_A_DAY),
    (
        "was closed before its agent took this message",
        CLOSED_BEFORE,
    ),
    ("session no longer exists", CLOSED),
    (" state error:", TOO_BUSY),
    ("could not be woken", NOT_AWAKE),
    ("cannot be woken", NOT_AWAKE),
    ("session could not be started", NOT_AWAKE),
    (" Wake failed:", NOT_AWAKE),
    (
        "so nothing was sent and Ghostex cleared that input box",
        NOT_TAKEN,
    ),
    ("kept the message in its input box", IN_INPUT_BOX),
    ("message submitted in its input box", SLOW_START),
    ("in the middle of a turn for five minutes", BUSY),
    (
        "input box had text in it that Ghostex couldn't clear",
        OTHER_TEXT,
    ),
    ("terminal draft", OTHER_TEXT),
    ("different unsent text", OTHER_TEXT),
    ("terminal has unsent text", OTHER_TEXT),
    ("preserving its current draft", OTHER_TEXT),
    ("in Empryo's input box", OTHER_TEXT),
    ("it in chat before sending", NEEDS_ANSWER),
    ("queued message was not sent", NEEDS_ANSWER),
    ("waiting for your approval", NEEDS_ANSWER),
    ("panel over the input box did not close", PANEL_OPEN),
    ("side conversation did not close", PANEL_OPEN),
    ("switching between Terminal and Native mode", SWITCHING),
    ("before it started a conversation", NOT_RUNNING),
    ("so the agent was not started", NOT_RUNNING),
    ("stopped before it took the message", NOT_RUNNING),
    ("in this session is not running", NOT_RUNNING),
    ("isn't running in its terminal", NOT_RUNNING),
    ("refused the message", REFUSED),
    ("is not a file on this machine", PICTURE_GONE),
    ("attachment does not exist on this machine", PICTURE_GONE),
    ("image file does not exist on this machine", PICTURE_GONE),
    ("is larger than 64 MB", PICTURE_BIG),
    ("handed off to", MOVED),
    ("verified successor", MOVING),
    ("send was cancelled", STOPPED),
    ("did not accept the pasted message", NOT_TAKEN),
    ("didn't take your message", NOT_TAKEN),
    ("showed up twice in the agent's input box", NOT_TAKEN),
    ("could not be verified before Enter", NOT_TAKEN),
    ("input box is not on screen", NOT_TAKEN),
    ("input box is not accepting input", NOT_TAKEN),
    ("input box changed just as", NOT_TAKEN),
    ("screen could not be read", NOT_SEEN),
    ("asked to resume", CHAT_NOT_FOUND),
    ("could not restart", NOT_RESTARTED),
    ("prompt could not be delivered", NO_REASON),
];

/// What the card says when the chat could not wake because its folder is not there, as on a drive
/// that isn't connected (`folder_away_reason` in server/src/session_chat_send_wake.rs).
///
/// CDXC:SessionChat 2026-12-31 DECISION: User: "i get error when i tried to prompt a session on a
/// folder that isn't available cuz my hdd isn't connected pls fix". The card names the folder. A
/// gxserver that says "no longer exists" is an older one, which does not send the message by itself
/// once the folder is back, so its card doesn't promise that.
fn folder_away(raw: &str) -> Option<String> {
    if !raw.contains("cannot be woken") {
        return None;
    }
    let (_, rest) = raw.split_once("its folder ")?;
    let before = |end: &str| rest.rsplit_once(end).map(|(folder, _)| folder.trim());
    if let Some(folder) = before(" can't be reached because its drive isn't connected") {
        return Some(format!("This chat's folder is on a drive that isn't connected: {folder}. Connect it and your message goes out by itself, or press Retry."));
    }
    if let Some(folder) = before(" can't be reached") {
        return Some(format!("This chat's folder can't be reached: {folder}. Your message goes out by itself once it's back, or press Retry."));
    }
    let folder = before(" no longer exists")?;
    Some(format!(
        "This chat's folder can't be reached: {folder}. Put it back, then try again."
    ))
}

/// Words of Ghostex's own insides, and the marks of raw output, which a card never shows.
const INSIDE_WORDS: &[&str] = &[
    "gxserver",
    "session",
    "sessions",
    "turn",
    "transcript",
    "composer",
    "delivery",
    "provider",
    "origin",
    "conversation",
    "zmx",
    "daemon",
    "worker",
    "sqlite",
    "json",
    "rpc",
    "stderr",
    "stdout",
    "errno",
    "panic",
    "task",
    "native",
    "http",
    "https",
    "null",
    "undefined",
];
const RAW_MARKS: &[&str] = &["::", "://", "os error", "error:", "exit code", "--", "…"];
const LONGEST: usize = 180;

/// The chat's own sentences about a message to another computer. They hold the computer's name,
/// which may be anything (`native-mac`, `build_2`), so they are shown as they are.
const CANT_REACH: &str = " can’t be reached.";
const CHECKING: (&str, &str) = ("Checking whether ", " already has it…");
const SET_UP_AGAIN: (&str, &str) = (
    "The connection to ",
    " was set up again after you wrote this.",
);

pub fn cant_reach(computer: &str) -> String {
    format!("{computer}{CANT_REACH}")
}

/// Why a message written under an earlier pairing of its computer's entry did not go by itself.
pub fn set_up_again(computer: &str) -> String {
    format!("{}{computer}{}", SET_UP_AGAIN.0, SET_UP_AGAIN.1)
}

pub fn checking(computer: &str) -> String {
    format!("{}{computer}{}", CHECKING.0, CHECKING.1)
}

fn is_own(text: &str) -> bool {
    text.ends_with(CANT_REACH)
        || [CHECKING, SET_UP_AGAIN]
            .iter()
            .any(|(before, after)| text.starts_with(before) && text.ends_with(after))
}

/// What the card says, and gxserver's own text when that says something else.
pub struct NotSentWords {
    pub sentence: String,
    pub details: Option<String>,
}

pub fn not_sent_words(reason: &str) -> NotSentWords {
    let raw = plain_reason(reason);
    if raw.is_empty() {
        return NotSentWords {
            sentence: NO_REASON.to_string(),
            details: None,
        };
    }
    if let Some(sentence) = folder_away(&raw) {
        return NotSentWords {
            sentence,
            details: Some(raw),
        };
    }
    let known = KNOWN
        .iter()
        .find(|(piece, _)| raw.contains(piece))
        .map(|(_, sentence)| *sentence);
    let sentence = match known {
        Some(sentence) => sentence,
        None if is_own(&raw) || reads_plainly(&raw) => &raw,
        None => UNKNOWN,
    };
    NotSentWords {
        sentence: sentence.to_string(),
        details: (sentence != raw).then_some(raw),
    }
}

/// The same words for a place with no Details, with the "Not sent." a row of the chat's own leads
/// with kept.
pub fn note_words(reason: &str) -> String {
    let sentence = not_sent_words(reason).sentence;
    if reason.trim_start().starts_with("Not sent.") {
        format!("Not sent. {sentence}")
    } else {
        sentence
    }
}

fn reads_plainly(text: &str) -> bool {
    if text.chars().count() > LONGEST || !text.ends_with(['.', '!', '?']) {
        return false;
    }
    if !text.starts_with(|first: char| first.is_uppercase() || first.is_ascii_digit()) {
        return false;
    }
    if text.contains(['{', '}', '`', '\\', '<', '>', '=', '_', '\n', ';', '/']) {
        return false;
    }
    let lower = text.to_lowercase();
    if RAW_MARKS.iter().any(|mark| lower.contains(mark)) {
        return false;
    }
    if text.matches(". ").count() + text.matches("? ").count() + text.matches("! ").count() > 1 {
        return false;
    }
    // `projectId` and its like; `iPhone` and `macOS` are names.
    let inside_name = |word: &str| {
        word.starts_with(|c: char| c.is_ascii_lowercase())
            && word.contains(|c: char| c.is_ascii_uppercase())
            && !["iPhone", "iPad", "macOS"].contains(&word)
    };
    if text.split(|c: char| !c.is_alphanumeric()).any(inside_name) {
        return false;
    }
    !lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| INSIDE_WORDS.contains(&word))
}
