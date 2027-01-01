//! How a refusal or failure the chat shows on its own (the chat box's error, the chat's own load
//! error) is drawn: a one-line card with a tone, a short title, a status chip and the whole
//! message behind it.

use serde_json::{json, Value};

/// The longest lead-in (in characters) that still reads as a title on one line.
const TITLE_MAX: usize = 72;

/// CDXC:SessionChat 2026-11-08 DECISION: User: "i really hate those red line errors we have now let's give them better look please put them in a card just like we have for Message to / Message from and can expand to understand more". An error or wait the chat shows on its own (the chat box's refusal, the chat's own load error) is a one-line card in the Message to / Message from family, collapsed by default: a tinted warning tile (red for a failure, amber for a wait), a one-line title, a status chip (Failed, Waiting), and on opening the whole message and the actions the line used to carry (Retry, Open terminal). No red text. The title is the message's own lead-in (the words before its first colon, else its first sentence), never reworded here; `detail` is the whole message, empty when the title already says all of it. Desktop, the GPUI web build and the phone all draw this one value.
///
/// CDXC:SessionChat 2026-12-27 DECISION: User, of the drawing of the phone's errors ("“Failed” repeats the sentence above it, and nobody needs that long number. A short title, then what to do, the rest behind Details"): "Do all of these". On the phone the card is open: the title, the rest of the message under it, the buttons, and Details only for what is long or carries a long number (`apps/mobile/app/src/components/common/errorWords.ts`), with no chip. The desktop and the web build keep the one-line card above.
pub fn error_card(message: &str, code: Option<&str>) -> Value {
    let message = message.trim();
    let wait = matches!(code, Some("approvalRequired"));
    let title = lead_in(message);
    let detail = if title == message.trim_end_matches('.') {
        ""
    } else {
        message
    };
    json!({
        "tone": if wait { "wait" } else { "error" },
        "title": title,
        "chip": if wait { "Waiting" } else { "Failed" },
        "detail": detail,
    })
}

/// The words before the first `": "`, else the first sentence, when either is a short lead-in to
/// something longer; otherwise the whole message (the renderer truncates it to one line).
fn lead_in(message: &str) -> &str {
    let first_line = message.lines().next().unwrap_or("").trim();
    let short = |lead: &str| (3..=TITLE_MAX).contains(&lead.chars().count());
    if let Some((lead, rest)) = first_line.split_once(": ") {
        if short(lead) && !rest.trim().is_empty() {
            return lead.trim();
        }
    }
    if let Some(end) = first_line.find(". ") {
        if short(&first_line[..end]) {
            return &first_line[..end];
        }
    }
    first_line.trim_end_matches('.')
}

/// The longest first sentence (in characters) a toast shows as its title.
const TOAST_TITLE_MAX: usize = 60;

/// A chat toast's one message as a title and a description: the first sentence when it is short
/// and more follows, else the words before a `": "`, else the whole message as the title with no
/// description.
///
/// CDXC:SessionChat 2026-12-08 WHY: the chat core's toasts carry one message (`Effect::Toast`), and the desktop drew every one as a bold title, a whole sentence or two long, with no description, against the card wording rule (2 to 6 words, then at most two plain sentences). The phone shows the message as the toast's body, which reads fine there, so only the desktop splits it, here, so the core's wording decides both.
pub fn toast_title_and_detail(message: &str) -> (String, String) {
    let message = message.trim();
    let short = |lead: &str| (2..=TOAST_TITLE_MAX).contains(&lead.trim().chars().count());
    if let Some(end) = message.find(". ") {
        let (lead, rest) = (&message[..end], message[end + 2..].trim());
        if short(lead) && !rest.is_empty() {
            return (lead.trim().to_string(), rest.to_string());
        }
    }
    if let Some((lead, rest)) = message.split_once(": ") {
        if short(lead) && !rest.trim().is_empty() {
            let rest = rest.trim();
            let mut first = rest.chars();
            let rest = match first.next() {
                Some(letter) => letter.to_uppercase().collect::<String>() + first.as_str(),
                None => String::new(),
            };
            return (lead.trim().to_string(), rest);
        }
    }
    (message.trim_end_matches('.').to_string(), String::new())
}

/// A failure toast's message: a short title sentence saying what did not happen, then the
/// computer's own reason, or "Try again." when it gave none ([`toast_title_and_detail`] splits
/// them on the desktop).
pub fn failure_toast_message(title: &str, reason: &str) -> String {
    let reason = reason.trim();
    if reason.is_empty() {
        format!("{title}. Try again.")
    } else {
        format!("{title}. {reason}")
    }
}
